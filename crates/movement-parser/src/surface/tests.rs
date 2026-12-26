//! Every construct of the design's §2: the new spelling reads as the old,
//! canonical one does (the same lowering), and the old spelling is refused
//! with a fix whose result reads the same again.

use serde_json::Value;

use super::{Edit, canonicalize};
use crate::util::utf16::Utf16;

fn lowered(text: &str) -> Value {
    let tree = crate::expr::parse_expression(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    match crate::lowering::lower_expression(&tree, text) {
        Ok(e) => serde_json::to_value(e).unwrap(),
        Err(r) => serde_json::json!({ "refused": r.message }),
    }
}

/// `lowered` with an alias read's `fieldOnly` mark gone: the bare field.
fn without_field_only(mut value: Value) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(object) => {
                object.remove("fieldOnly");
                object.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    value
}

fn findings(text: &str) -> Vec<super::Finding> {
    let mut tree = crate::expr::parse_expression_raw(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    canonicalize(&mut tree, &Utf16::new(text))
}

fn apply(text: &str, edits: &[Edit]) -> String {
    let src = Utf16::new(text);
    let mut edits = edits.to_vec();
    edits.sort_by_key(|e| std::cmp::Reverse(e.at.start));
    let mut units = src.units().to_vec();
    for e in edits {
        units.splice(e.at.start..e.at.end, e.text.encode_utf16());
    }
    String::from_utf16(&units).unwrap()
}

/// Applies every fix, outermost first, until none is left (an outer fix is
/// written from the original text, so an inner one comes round again).
fn upgraded(text: &str) -> String {
    let mut text = text.to_string();
    for _ in 0..8 {
        let found = findings(&text);
        if found.is_empty() {
            return text;
        }
        let mut taken: Vec<Edit> = Vec::new();
        for f in found.iter().rev() {
            for e in f.edits.clone().unwrap_or_else(|| panic!("{text}: no fix for {}", f.message)) {
                if taken.iter().all(|t| e.at.end <= t.at.start || e.at.start >= t.at.end) {
                    taken.push(e);
                }
            }
        }
        text = apply(&text, &taken);
    }
    panic!("{text}: fixes did not settle")
}

/// `new` reads as `old`, its canonical spelling, does; `old` is refused, and
/// its fixes give a text that reads as `new` does.
fn same(new: &str, old: &str) {
    assert!(findings(new).is_empty(), "{new}: {:?}", findings(new));
    let want = lowered(old);
    assert_eq!(lowered(new), want, "{new} vs {old}");
    assert!(!findings(old).is_empty(), "{old} is refused");
    let fixed = upgraded(old);
    assert_eq!(lowered(&fixed), want, "{old} upgraded to {fixed}");
}

#[test]
fn core_words() {
    same("map(rows, (r) => r.Name, { concurrency: 2 })", "MAP(rows, { concurrency: 2 }, (r) => r.Name)");
    same("filter(lines, (t) => Text.length(t) > 0)", "FILTER(lines, (t) => LENGTH(t) > 0)");
    same("reduce(lines, (acc, t) => acc + Text.length(t), 0)", "REDUCE(lines, 0, (acc, t) => acc + LENGTH(t))");
    same("count(co-[t:Team]->)", "COUNT(co-[t:Team]->)");
    same("first(xs)", "FIRST(xs)");
    same("only(co-[t:Team]->)", "ONLY(co-[t:Team]->)");
    same("coalesce(a, b, \"unknown\")", "COALESCE(a, b, \"unknown\")");
    same("members(<Thesis>)", "MEMBERS(<Thesis>)");
    // `ai` is removed: read into the tree its old spelling names, and
    // nothing said here, in either spelling (the checker refuses the tree).
    assert!(findings("ai(prompt, { tier: \"careful\" })").is_empty() && findings("AI(prompt, \"careful\")").is_empty());
    assert_eq!(lowered("ai(prompt, { tier: \"careful\" })"), lowered("AI(prompt, \"careful\")"));
    same("callback(() => `Chase`(company))", "callback(`Chase`(company))");
    // Inside an expression `fail` is the call `ERROR(…)`, a value that never
    // arrives (the checkers type it).
    assert!(findings("coalesce(only(xs), fail(\"no #ops\"))").is_empty());
    assert_eq!(lowered("coalesce(only(xs), fail(\"no #ops\"))"), lowered("COALESCE(ONLY(xs), ERROR(\"no #ops\"))"));
    // `sort` is retired (`sort_is_retired_and_still_read_into_its_tree`).
}

/// What the retired `sort` says where nothing types its members.
const RETIRED_SORT: &str = "the retired spelling `sort` is replaced by `Number.sort` for a list of numbers, `Text.sort` for a list of text, `Date.sort` for a list of dates or `DateTime.sort` for a list of date and times";

/// `sort` is retired: refused by name, with no fix of its own (which sort
/// it is now is its members' type, which the checker knows and writes the
/// fix from), and still read into the tree it named, so the checker can
/// type it: with no key, by its order alone, or keyed by the member itself.
/// A settings mistake is not judged until it is renamed.
#[test]
fn sort_is_retired_and_still_read_into_its_tree() {
    for (written, tree) in [
        ("sort(xs)", "SORT(xs)"),
        ("sort(xs, { order: \"desc\" })", "SORT(xs, DESC)"),
        ("sort(xs, { order: \"asc\" })", "SORT(xs, asc)"),
        ("sort(xs, (x) => x, { order: \"desc\" })", "SORT(xs, DESC)"),
        ("sort(xs, { order: o })", "SORT(xs)"),
        ("Sort(xs, { order: \"desc\" })", "SORT(xs, DESC)"),
    ] {
        let found = findings(written);
        assert_eq!(found.len(), 1, "{written}: {found:?}");
        assert_eq!((found[0].code, found[0].edits.is_none()), (super::SPELLING_CODE, true), "{written}");
        assert_eq!(found[0].message, RETIRED_SORT.replace("`sort`", &format!("`{}`", written.split('(').next().unwrap())), "{written}");
        assert_eq!(lowered(written), lowered(tree), "{written}");
    }
    // Inside walk brackets alike.
    let walk = "co-[o:Orders WHERE first(sort(o.Scores, { order: \"desc\" })) > 1]->";
    assert_eq!(findings(walk).iter().map(|f| f.message.as_str()).collect::<Vec<_>>(), [RETIRED_SORT]);
    assert_eq!(lowered(walk), lowered("co-[o:Orders WHERE FIRST(SORT(o.Scores, DESC)) > 1]->"));
}

/// A typed sort with no key is its family function, its order the text
/// `"desc"`; by a function key it is the op its table row names
/// (`SORTBY_NUMBER`), its settings where `sort`'s go; the tree's name is no
/// spelling, refused as the typed sort's.
#[test]
fn typed_sorts_read_as_family_functions_or_keyed_ops() {
    use crate::lowering::expression::SortCompare;
    use crate::surface::table::{keyed_callee, keyed_sort};
    let function = |text: &str| {
        let lowered = lowered(text);
        (lowered["fn"].as_str().map(str::to_string), lowered["args"].as_array().map(|a| a.iter().map(|a| a["value"].clone()).collect::<Vec<_>>()))
    };
    for (sort, id) in [("Number.sort", "number.sort"), ("Text.sort", "text.sort"), ("Date.sort", "date.sort"), ("DateTime.sort", "datetime.sort")] {
        let plain = format!("{sort}(xs)");
        assert!(findings(&plain).is_empty(), "{plain}");
        assert_eq!(function(&plain).0.as_deref(), Some(id));
        for order in ["asc", "desc"] {
            let ordered = format!("{sort}(xs, {{ order: \"{order}\" }})");
            assert!(findings(&ordered).is_empty(), "{ordered}");
            assert_eq!(function(&ordered), (Some(id.to_string()), Some(vec![Value::Null, Value::String(order.into())])), "{ordered}");
        }
        // Keyed by the member itself: the plain sort.
        assert_eq!(lowered(&format!("{sort}(xs, (x) => x, {{ order: \"desc\" }})")), lowered(&format!("{sort}(xs, {{ order: \"desc\" }})")));
        // Settings other than an order written in place are refused, and the
        // sort is read without them.
        assert_eq!(findings(&format!("{sort}(xs, {{ order: o }})"))[0].code, super::SETTINGS_CODE);
        assert_eq!(lowered(&format!("{sort}(xs, (x) => x, {{ order: o }})")), lowered(&format!("{sort}(xs)")));
    }
    for (new, canonical) in [
        ("Number.sort(rows, (r) => r.score, { order: \"desc\" })", "SORTBY_NUMBER(rows, { order: \"desc\" }, (r) => r.score)"),
        ("Text.sort(rows, (r) => r.name)", "SORTBY_TEXT(rows, (r) => r.name)"),
        ("first(Date.sort(rows, key))", "FIRST(SORTBY_DATE(rows, key))"),
        ("DateTime.sort(rows, (r) => r.at)", "SORTBY_DATETIME(rows, (r) => r.at)"),
    ] {
        assert!(findings(new).is_empty(), "{new}: {:?}", findings(new));
        assert_eq!(lowered(new), lowered(canonical), "{new}");
    }
    assert_eq!(upgraded("SORTBY_NUMBER(rows, { order: \"desc\" }, (r) => r.score)"), "Number.sort(rows, (r) => r.score, { order: \"desc\" })");
    assert_eq!(keyed_sort("SORTBY"), Some(None));
    assert_eq!(keyed_sort("SORTBY_NUMBER"), Some(Some(SortCompare::Number)));
    assert_eq!(keyed_sort("SORTBY_DATETIME"), Some(Some(SortCompare::Datetime)));
    assert_eq!(keyed_sort("sortby_number"), None);
    assert_eq!(keyed_sort("SORT"), None);
    assert_eq!(keyed_callee("SORT"), "SORTBY");
    assert_eq!(keyed_callee("TEXT.SORT"), "SORTBY_TEXT");
}

/// `sort` by a function key reads as the collection op `SORTBY`, its
/// settings where `MAP`'s go, refused as retired (the checker writes its fix
/// from what the function answers).
#[test]
fn sort_by_a_function_key() {
    for (new, canonical) in [
        ("sort(rows, (r) => Text.lower(r.name), { order: \"desc\" })", "SORTBY(rows, { order: \"desc\" }, (r) => LOWER(r.name))"),
        ("sort(rows, (r) => r.score)", "SORTBY(rows, (r) => r.score)"),
        ("sort(rows, key)", "SORTBY(rows, key)"),
        ("first(sort(rows, (r) => r.score))", "FIRST(SORTBY(rows, (r) => r.score))"),
    ] {
        assert_eq!(findings(new).iter().map(|f| f.message.as_str()).collect::<Vec<_>>(), [RETIRED_SORT], "{new}");
        assert_eq!(lowered(new), lowered(canonical), "{new}");
    }
    // The tree's names are no spelling: each is refused as the retired
    // `sort` is, read as the older language read it, and never respelled
    // `sort`.
    for old in ["SORTBY(rows, { order: \"desc\" }, (r) => r.score)", "SORT(rows, `score`, DESC)", "SORT(rows, `Added At`)", "SORT(xs, DESC)"] {
        let found = findings(old);
        let written = old.split('(').next().unwrap();
        assert_eq!(found.len(), 1, "{old}: {found:?}");
        assert_eq!(found[0].message, RETIRED_SORT.replace("`sort`", &format!("`{written}`")), "{old}");
        assert!(found[0].edits.is_none(), "{old}");
    }
    assert_eq!(lowered("SORT(rows, `score`, DESC)")["orderBy"]["propertyTypeId"], "score");
    // The old field key: a function reading the field, its rewrite the
    // same only where no variable hides the field (`unsafe_if_bound`).
    let old = findings("SORT(rows, `score`, DESC)");
    assert_eq!(old[0].unsafe_if_bound, vec!["score".to_string(), "r".to_string()]);
    assert!(findings("SORT(xs, DESC)")[0].unsafe_if_bound.is_empty());
}

/// The retired sort's arguments as the typed sorts take them, from the
/// tree it is read into: the checker writes the whole call from these and
/// the typed sort's name (the tests of `listen-fire upgrade`).
#[test]
fn a_retired_sort_writes_its_arguments_as_the_typed_sorts_take_them() {
    for (written, args) in [
        ("SORT(rows, `score`, DESC)", "SORT(rows, (r) => r.score, { order: \"desc\" })"),
        ("SORT(rows, `Added At`)", "SORT(rows, (r) => r.`Added At`)"),
        ("SORT(xs, DESC)", "SORT(xs, { order: \"desc\" })"),
        ("SORT(xs, asc)", "SORT(xs, { order: \"asc\" })"),
        ("SORT(xs)", "SORT(xs)"),
        ("sort(xs)", "sort(xs)"),
        ("sort(xs, { order: \"desc\" })", "sort(xs, { order: \"desc\" })"),
        ("SORT(xs, { order: \"desc\" })", "SORT(xs, { order: \"desc\" })"),
    ] {
        let src = Utf16::new(written);
        let mut tree = crate::expr::parse_expression_raw(written).unwrap();
        canonicalize(&mut tree, &src);
        let crate::tree::MExpr::Call { args: tree_args, .. } = &tree else { panic!("{written}") };
        let read = super::canonical::sort_arguments(tree_args, &src).unwrap_or_else(|| panic!("{written}"));
        let mut units = src.units().to_vec();
        let mut edits = read.edits.clone();
        edits.sort_by_key(|e| std::cmp::Reverse(e.at.start));
        for e in edits {
            units.splice(e.at.start..e.at.end, e.text.encode_utf16());
        }
        assert_eq!(String::from_utf16(&units).unwrap(), args, "{written}");
    }
    let src = Utf16::new("SORT(xs, 1)");
    let tree = crate::expr::parse_expression_raw("SORT(xs, 1)").unwrap();
    let crate::tree::MExpr::Call { args, .. } = &tree else { panic!() };
    assert_eq!(super::canonical::sort_arguments(args, &src), None);
}

#[test]
fn namespaces() {
    for (new, old) in [
        ("Text.upper(Text.trim(m.Subject))", "UPPER(TRIM(m.Subject))"),
        ("Text.lower(t)", "LOWER(t)"),
        ("Text.split(t, \",\")", "SPLIT(t, \",\")"),
        ("Text.concat(a, b)", "CONCAT(a, b)"),
        ("Text.join(xs, \", \")", "JOIN(xs, \", \")"),
        ("Text.chunks(t, { size: 10, overlap: 2 })", "CHUNKS(t, { size: 10, overlap: 2 })"),
        ("Text.regexExtract(t, \"a+\")", "TEXT.REGEX_EXTRACT(t, \"a+\")"),
        ("Text.slug(t)", "TEXT.SLUG(t)"),
        ("Text.pairs(r)", "TEXT.PAIRS(r)"),
        ("Json.stringify(v)", "TEXT.SERIALISE(v, \"JSON\")"),
        ("Number.abs(n)", "ABS(n)"),
        ("Number.round(n)", "ROUND(n)"),
        ("Number.floor(n)", "FLOOR(n)"),
        ("Number.ceil(n)", "CEIL(n)"),
        ("Number.parse(v)", "NUMBER(v)"),
        ("Number.format(n, \"compact\")", "NUMBER.FORMAT(n, \"compact\")"),
        ("Number.sum(xs)", "NUMBER.SUM(xs)"),
        ("Number.average(xs)", "NUMBER.AVERAGE(xs)"),
        ("Number.smallest(xs)", "NUMBER.SMALLEST(xs)"),
        ("Number.largest(xs)", "NUMBER.LARGEST(xs)"),
        ("Number.toText(n)", "NUMBER.TO_TEXT(n)"),
        ("Number.pow(n, 2)", "NUMBER.POW(n, 2)"),
        ("Number.max(a, b)", "NUMBER.MAX(a, b)"),
        ("Number.min(a, b)", "NUMBER.MIN(a, b)"),
        ("Number.modulo(a, b)", "NUMBER.MODULO(a, b)"),
        ("Number.trunc(n)", "NUMBER.TRUNC(n)"),
        ("Number.sqrt(n)", "NUMBER.SQRT(n)"),
        ("Number.exp(n)", "NUMBER.EXP(n)"),
        ("Number.log(n)", "NUMBER.LOG(n)"),
        ("Number.product(xs)", "NUMBER.PRODUCT(xs)"),
        ("Number.looselyEquals(a, b, t)", "NUMBER.LOOSELY_EQUALS(a, b, t)"),
        ("Number.toBaseText(n, 16)", "NUMBER.TO_BASE_TEXT(n, 16)"),
        ("Number.baseParse(t, 16)", "NUMBER.BASE_PARSE(t, 16)"),
        ("Number.bitwiseAnd(a, b)", "NUMBER.BITWISE_AND(a, b)"),
        ("Number.bitwiseOr(a, b)", "NUMBER.BITWISE_OR(a, b)"),
        ("Number.bitwiseExclusiveOr(a, b)", "NUMBER.BITWISE_EXCLUSIVE_OR(a, b)"),
        ("Number.bitwiseNot(n)", "NUMBER.BITWISE_NOT(n)"),
        ("Number.bitwiseShiftLeft(n, 2)", "NUMBER.BITWISE_SHIFT_LEFT(n, 2)"),
        ("Number.bitwiseShiftRight(n, 2)", "NUMBER.BITWISE_SHIFT_RIGHT(n, 2)"),
        ("Boolean.toText(b)", "BOOLEAN.TO_TEXT(b)"),
        ("Date.parse(t)", "DATE.PARSE(t)"),
        ("Date.addDays(d, 3)", "DATE.ADD_DAYS(d, 3)"),
        ("Date.daysBetween(a, b)", "DATE.DAYS_BETWEEN(a, b)"),
        ("Date.format(v, \"yyyy\")", "DATE.FORMAT(v, \"yyyy\")"),
        ("Date.today(zone)", "DATE.TODAY(zone)"),
        ("DateTime.at(d, \"09:00\", zone)", "DATETIME.AT(d, \"09:00\", zone)"),
        ("DateTime.toIso(v)", "DATE.FORMAT_ISO(v)"),
        ("DateTime.parse(t)", "DATETIME.PARSE(t)"),
        ("DateTime.toDate(t)", "DATETIME.TO_DATE(t)"),
        ("DateTime.format(t, \"YYYY\")", "DATETIME.FORMAT(t, \"YYYY\")"),
        ("Currency.numberFromFigure(f)", "CURRENCY.GET_NUMBER_FROM_FIGURE(f)"),
        ("Currency.codeFromFigure(f)", "CURRENCY.GET_CODE_FROM_FIGURE(f)"),
        ("Currency.formatFigure(n, \"USD\")", "CURRENCY.FORMAT_FIGURE(n, \"USD\")"),
        ("Url.host(t)", "URL.HOST(t)"),
        ("Url.parse(t)", "URL.PARSE(t)"),
        ("Url.toText(p)", "URL.TO_TEXT(p)"),
        ("Url.origin(t)", "URL.ORIGIN(t)"),
        ("Url.merge(a, b)", "URL.MERGE(a, b)"),
        ("Url.pathSegments(t)", "URL.PATH_SEGMENTS(t)"),
        ("Url.parseQuery(t)", "URL.PARSE_QUERY(t)"),
        ("Url.queryToText(p)", "URL.QUERY_TO_TEXT(p)"),
        ("Url.percentEncode(t)", "URL.PERCENT_ENCODE(t)"),
        ("Url.percentDecode(t)", "URL.PERCENT_DECODE(t)"),
        ("Number.random(n)", "NUMBER.RANDOM(n)"),
        ("List.shuffle(xs)", "LIST.SHUFFLE(xs)"),
        ("List.sample(xs, n)", "LIST.SAMPLE(xs, n)"),
        ("List.last(xs)", "LAST(xs)"),
        ("List.from(co-[t:Team]->)", "COLLECT(co-[t:Team]->)"),
        ("List.compact(a, b)", "MULTI(a, b)"),
        ("List.groupBy(xs, (x) => x.k)", "GROUPBY(xs, (x) => x.k)"),
        ("List.keyBy(xs, (x) => x.k)", "KEYBY(xs, (x) => x.k)"),
        ("List.distinct(xs)", "LIST.DISTINCT(xs)"),
        ("Dict.keys(d)", "DICT.KEYS(d)"),
        ("Dict.values(d)", "DICT.VALUES(d)"),
        ("Dict.entries(d)", "DICT.ENTRIES(d)"),
        ("File.from(content, \"text\")", "FILE(content, \"text\")"),
        ("File.read(f)", "READ(f)"),
        ("xs[0]", "AT(xs, 0)"),
        ("d[key]", "AT(d, key)"),
    ] {
        same(new, old);
    }
    // A retired spelling still reads into the tree it named, so the checker
    // can type its argument; refused, with no rewrite the parser can know
    // (the checker writes the one its argument's type allows).
    for (retired, canonical) in [("List.sum(xs)", "SUM(xs)"), ("List.avg(xs)", "AVG(xs)"), ("List.min(xs)", "MIN(xs)"), ("List.max(xs)", "MAX(xs)"), ("Text.from(v)", "TOSTRING(v)"), ("Date.from(v)", "DATE(v)"), ("DateTime.from(v)", "DATETIME(v)")] {
        assert_eq!(lowered(retired), lowered(canonical), "{retired} vs {canonical}");
        for written in [retired, canonical] {
            let found = findings(written);
            assert_eq!(found.len(), 1, "{written}: {found:?}");
            assert!(found[0].edits.is_none() && found[0].message.starts_with(&format!("the retired spelling `{}`", written.split('(').next().unwrap())), "{written}: {found:?}");
        }
    }
    // A retired membership test reads into the tree its call does; whether
    // the side that holds is text or a list decides the call, which only the
    // checker can tell, so the parser fixes neither.
    for (call, retired) in [("Text.includes(x, \"pdf\")", "x CONTAINS \"pdf\""), ("List.includes(xs, v)", "v IN xs")] {
        assert_eq!(lowered(call), lowered(retired), "{call} vs {retired}");
        let found = findings(retired);
        assert_eq!(found.len(), 1, "{retired}: {found:?}");
        assert!(found[0].edits.is_none() && !found[0].safe, "{retired}: {found:?}");
    }
    // A text key stays an index: `d.k` is a field read, which on a record
    // answers where `AT(d, "k")` refused. A non-primary object is grouped,
    // and a grouped object is indexed (`(a).k` does not lower).
    assert_eq!(upgraded("AT(d, \"k\")"), "d[\"k\"]");
    same("d[\"k\"]", "AT(d, \"k\")");
    assert_eq!(upgraded("AT(a + b, 0)"), "(a + b)[0]");
    same("(a + b)[0]", "AT(a + b, 0)");
    assert_eq!(upgraded("AT(IF c THEN d ELSE e END, \"k\")"), "(c ? d : e)[\"k\"]");
    same("(c ? d : e)[\"k\"]", "AT(IF c THEN d ELSE e END, \"k\")");
    assert_eq!(upgraded("AT(COALESCE(d, e), \"k\")"), "coalesce(d, e)[\"k\"]");
}

#[test]
fn operators_and_conditionals() {
    same("x != null && (a || b)", "x != NULL AND (a OR b)");
    same("domain != null ? \"https://${domain}\" : \"\"", "IF domain != NULL THEN \"https://${domain}\" ELSE \"\" END");
    // A presence test changes its tree, not only its spelling (`ISNULL` and
    // `EXISTS` on a value become comparisons with null): the rewrite is
    // pinned as text.
    assert_eq!(upgraded("NOT ISNULL(x) AND (a OR b)"), "!(x == null) && (a || b)");
    assert_eq!(upgraded("IF EXISTS(domain) THEN 1 ELSE 2 END"), "(domain != null) ? 1 : 2");
    assert_eq!(upgraded("ISNULL(x)"), "x == null");
    same("[true, false, null]", "[TRUE, FALSE, NULL]");
    same("rec is <crm-[:People]->>", "rec IS <crm-[:People]->>");
    same("!done", "NOT done");
    same("a ? b ? 1 : 2 : 3", "IF a THEN IF b THEN 1 ELSE 2 END ELSE 3 END");
}

/// The first hop WHERE in a lowered walk.
fn hop_filter(lowered: &Value) -> Option<Value> {
    match lowered {
        Value::Object(o) => o.get("expressionFilter").cloned().or_else(|| o.values().find_map(hop_filter)),
        Value::Array(items) => items.iter().find_map(hop_filter),
        _ => None,
    }
}

#[test]
fn a_narrowing_key_does_not_depend_on_how_the_field_read_is_spelled() {
    use crate::catalog::helpers::refinement_key;
    let key = |text: &str| refinement_key("Record Change", &hop_filter(&lowered(text)).expect("a hop WHERE"));
    let alias = key("at-[e:`Record Change` WHERE e.action == \"record.created\" AND e.`table` == \"tblDeals\"]->");
    let bare = key("at-[:`Record Change` WHERE action == \"record.created\" AND `table` == \"tblDeals\"]->");
    assert!(lowered("at-[e:`Record Change` WHERE e.action == \"x\"]->").to_string().contains("fieldOnly"));
    assert_eq!(alias, bare);
    // What a host registers: its own filter, no spelling marks.
    let host = serde_json::json!({ "type": "logical", "op": "and", "operands": [
        { "type": "compare", "op": "eq", "left": { "type": "edge_property", "propertyTypeId": "action" }, "right": { "type": "static", "value": "record.created" } },
        { "type": "compare", "op": "eq", "left": { "type": "edge_property", "propertyTypeId": "table" }, "right": { "type": "static", "value": "tblDeals" } },
    ] });
    let bare_filter = hop_filter(&lowered("at-[:`Record Change` WHERE action == \"record.created\" AND `table` == \"tblDeals\"]->")).unwrap();
    assert_eq!(bare_filter, host);
    assert_eq!(alias, refinement_key("Record Change", &host));
}

#[test]
fn presence_and_walks() {
    same("exists(msg-[:Attachments]->)", "EXISTS(msg-[:Attachments]->)");
    assert_eq!(upgraded("EXISTS(ch.`Topic`)"), "ch.`Topic` != null");
    // From 0.13 `exists` also takes a name or a field read off one: its presence.
    for value in ["exists(r)", "exists(c.Previous)"] {
        assert!(findings(value).is_empty(), "{value}: {:?}", findings(value));
    }
    assert_eq!(lowered("exists(c.Previous)"), lowered("c.Previous != null"));
    // In a hop's WHERE, a field read through the alias is the bare field, as
    // `c.Previous` itself reads there.
    let in_where = "at-[c:Changes WHERE exists(c.Previous) AND c.Previous.Stage == \"x\"]->";
    assert!(findings(in_where).is_empty(), "{:?}", findings(in_where));
    assert_eq!(lowered(in_where), lowered("at-[c:Changes WHERE c.Previous != null AND c.Previous.Stage == \"x\"]->"));
    // From 0.14 a name read at a literal index too, and a field read off one.
    for (value, test) in [("exists(l[1])", "l[1] != null"), ("exists(d[\"a\"])", "d[\"a\"] != null"), ("exists(l[1].Stage)", "l[1].Stage != null")] {
        assert!(findings(value).is_empty(), "{value}: {:?}", findings(value));
        assert_eq!(lowered(value), lowered(test), "{value}");
    }
    // Anything else is no value read: its presence is written `!= null`.
    assert_eq!(upgraded("exists(f(x))"), "f(x) != null");
    assert_eq!(upgraded("exists(f(x)[1])"), "f(x)[1] != null");
    assert_eq!(upgraded("exists(l[i])"), "l[i] != null");
    // Inside walk brackets a built-in is spelled as outside them; the logic
    // words keep their CAPS (AND, any case).
    let walk = "crm-[c:Companies WHERE c.Categories == \"Customer\" AND Text.includes(Text.lower(c.Name), \"x\") ORDER BY c.`Created At` DESC LIMIT 10]->";
    assert!(findings(walk).is_empty(), "{:?}", findings(walk));
    // A field read through the hop's alias is the bare field (the gates and
    // the pushdown see the field they always saw), marked as only ever the
    // field: never a variable of the same name.
    let bare = "crm-[c:Companies WHERE Categories == \"Customer\" AND Text.includes(Text.lower(Name), \"x\") ORDER BY `Created At` DESC LIMIT 10]->";
    let read = lowered(walk);
    assert_eq!(read.to_string().matches(r#""fieldOnly":true"#).count(), 3, "{read}");
    assert_eq!(without_field_only(read), lowered(bare));
    // Another hop's alias, and a walk nested in the WHERE, keep their reads.
    let nested = "crm-[c:Companies]->-[t:Team WHERE c.Name == t.Name AND exists(t-[p:Posts WHERE t.Name == Title]->)]->";
    let nested_bare = "crm-[c:Companies]->-[t:Team WHERE c.Name == Name AND exists(t-[p:Posts WHERE t.Name == Title]->)]->";
    let read = lowered(nested);
    assert_eq!(read.to_string().matches(r#""fieldOnly":true"#).count(), 1, "{read}");
    assert_eq!(without_field_only(read), lowered(nested_bare));
    assert!(findings("ch-[m:Messages WHERE Text.includes(Text.lower(m.Text), \"urgent\")]->").is_empty());
    // A CAPS walk word, in any letter case, is retired (0.15): refused with
    // the everyday spelling, and read into the tree it always was, so an
    // adapter that pushes the predicate down sees the same one.
    for (written, everyday) in [("LOWER", "Text.lower"), ("lower", "Text.lower"), ("TRIM", "Text.trim"), ("COALESCE", "coalesce"), ("EXISTS", "exists"), ("ROUND", "Number.round")] {
        let walk = format!("ch-[m:Messages WHERE Text.includes({written}(m.Text), \"urgent\")]->");
        let found = findings(&walk);
        assert_eq!(found.len(), 1, "{written}: {found:?}");
        assert_eq!(found[0].message, format!("inside walk brackets `{written}` is written `{everyday}`, as it is outside them"));
        assert_eq!(found[0].edits.as_ref().unwrap()[0].text, everyday);
        assert_eq!(lowered(&walk), lowered(&format!("ch-[m:Messages WHERE Text.includes({everyday}(m.Text), \"urgent\")]->")), "{written}");
    }
    // A walk word whose everyday name is retired (`DATE` is `Date.from`) is
    // refused as that retired call is, never offered its name; the retired
    // call is refused inside the brackets too. Both read into the tree.
    for (written, retired) in [("DATE", "Date.from"), ("date", "Date.from"), ("DATETIME", "DateTime.from")] {
        for call in [written, retired] {
            let walk = format!("ch-[m:Messages WHERE {call}(m.At) == x]->");
            let found = findings(&walk);
            assert_eq!(found.len(), 1, "{call}: {found:?}");
            assert!(found[0].edits.is_none() && found[0].message.starts_with(&format!("the retired spelling `{call}` is replaced by")), "{call}: {found:?}");
            assert_eq!(lowered(&walk), lowered(&format!("ch-[m:Messages WHERE {}(m.At) == x]->", written.to_ascii_uppercase())), "{call}");
        }
    }
}

#[test]
fn wrong_case_and_unknown_members() {
    let f = findings("Upper(x)");
    assert_eq!(f[0].message, "the retired spelling `Upper` is written `Text.upper`");
    let f = findings("Map(xs, f)");
    assert_eq!(f[0].edits.as_ref().unwrap()[0].text, "map");
    let f = findings("Text.uper(x)");
    assert_eq!(f[0].code, super::UNKNOWN_MEMBER_CODE);
    assert!(f[0].message.starts_with("`Text` has no member `uper` (its members: `trim`, `lower`, `upper`, "), "{}", f[0].message);
    let f = findings("Text.Upper(x)");
    assert!(f[0].message.starts_with("`Text` has no member `Upper` — did you mean `Text.upper`? (its members: `trim`, "), "{}", f[0].message);
}

/// A member written as another language writes it is answered with the
/// built in it means and its signature, the call renamed (never safe) where
/// its arguments carry over one to one.
#[test]
fn a_member_spelled_as_another_language_names_the_built_in() {
    let named = |text: &str| {
        let f = findings(text);
        assert_eq!(f.len(), 1, "{text}: {f:?}");
        assert_eq!(f[0].code, super::UNKNOWN_MEMBER_CODE, "{text}");
        assert!(!f[0].safe, "{text}");
        // What the namespace has follows what was meant.
        let (said, has) = f[0].message.split_once(" (its members: ").unwrap_or_else(|| panic!("{text}: {}", f[0].message));
        assert!(has.ends_with(')'), "{text}: {has}");
        (said.to_string(), f[0].edits.as_ref().map(|edits| apply(text, edits)))
    };
    assert_eq!(
        named("Number.power(2, 8)"),
        ("`Number` has no member `power` — raise a number to a power with `Number.pow(base, exponent)`".into(), Some("Number.pow(2, 8)".into()))
    );
    assert_eq!(
        named("Number.squareRoot(n)"),
        ("`Number` has no member `squareRoot` — take a number's square root with `Number.sqrt(x)`".into(), Some("Number.sqrt(n)".into()))
    );
    assert_eq!(
        named("Number.square_root(n)"),
        ("`Number` has no member `square_root` — take a number's square root with `Number.sqrt(x)`".into(), Some("Number.sqrt(n)".into()))
    );
    // Another namespace's member of the same name.
    assert_eq!(named("Text.pow(2, 8)"), ("`Text` has no member `pow` — raise a number to a power with `Number.pow(base, exponent)`".into(), Some("Number.pow(2, 8)".into())));
    // Arguments that do not carry over (Python's `math.log(x, base)`) get no edit.
    assert_eq!(named("Number.logarithm(x, 10)").1, None);
}

/// The words of another language, the namespaces of Gleam and `Math`, and
/// the operators the language does not have: each answered by one table.
#[test]
fn the_wrong_spellings_table_answers_each_word() {
    use super::table::{meant, meant_by_operator};
    let hint = |written: &str| meant(written).map(|m| m.hint());
    assert_eq!(hint("Math.max").as_deref(), Some("take the larger of two numbers with `Number.max(a, b)`, or the largest of a list with `Number.largest(list)`"));
    assert_eq!(hint("math.sqrt").as_deref(), Some("take a number's square root with `Number.sqrt(x)`"));
    assert_eq!(hint("float.square_root").as_deref(), Some("take a number's square root with `Number.sqrt(x)`"));
    // The names the first version of the plan built before JavaScript's took over.
    assert_eq!(hint("Number.exponential").as_deref(), Some("raise e to a power with `Number.exp(x)`"));
    assert_eq!(hint("Number.logarithm").as_deref(), Some("take a number's natural logarithm with `Number.log(x)`"));
    assert_eq!(hint("Number.truncate").as_deref(), Some("drop a number's fraction with `Number.trunc(x)`"));
    assert_eq!(hint("int.to_base_string").as_deref(), Some("did you mean `Number.toBaseText`?"));
    assert_eq!(hint("int.bitwise_and").as_deref(), Some("did you mean `Number.bitwiseAnd`?"));
    assert_eq!(hint("pow").as_deref(), Some("raise a number to a power with `Number.pow(base, exponent)`"));
    assert_eq!(hint("power").as_deref(), Some("raise a number to a power with `Number.pow(base, exponent)`"));
    assert_eq!(hint("Number.power").as_deref(), Some("raise a number to a power with `Number.pow(base, exponent)`"));
    assert_eq!(hint("Math.pow").as_deref(), Some("raise a number to a power with `Number.pow(base, exponent)`"));
    // Nothing near, or more than one namespace holds it: no guess.
    assert_eq!(hint("Math.frobnicate"), None);
    assert_eq!(hint("sort"), None);
    let op = |written: &str| meant_by_operator(written).map(|m| m.hint());
    assert_eq!(op("**").as_deref(), Some("raise a number to a power with `Number.pow(base, exponent)`"));
    assert_eq!(op("<<").as_deref(), Some("shift the bits of a whole number left with `Number.bitwiseShiftLeft(n, by)`"));
    assert_eq!(op("~").as_deref(), Some("flip the bits of a whole number with `Number.bitwiseNot(n)`"));
}

/// The list built ins modelled on Gleam's `list`: each spelled as another
/// language spells it is answered with the one it means.
#[test]
fn a_wrong_spelling_of_a_list_built_in_is_answered_with_the_one_it_means() {
    use super::table::meant;
    let hint = |written: &str| meant(written).map(|m| m.hint());
    assert_eq!(hint("Text.take").as_deref(), Some("did you mean `List.take`?"));
    assert_eq!(hint("take").as_deref(), Some("did you mean `List.take`?"));
    assert_eq!(hint("List.key_find").as_deref(), Some("did you mean `List.keyFind`?"));
    assert_eq!(hint("List.sized_chunk").as_deref(), Some("did you mean `List.sizedChunk`?"));
    assert_eq!(hint("List.window_by_2").as_deref(), Some("did you mean `List.windowBy2`?"));
    assert_eq!(hint("List.combination_pairs").as_deref(), Some("did you mean `List.combinationPairs`?"));
    assert_eq!(hint("List.strict_zip").as_deref(), Some("did you mean `List.strictZip`?"));
    assert_eq!(hint("List.tail").as_deref(), Some("drop the first member of a list with `List.rest(list)`"));
    assert_eq!(hint("tail").as_deref(), Some("drop the first member of a list with `List.rest(list)`"));
    assert_eq!(hint("List.flatten").as_deref(), Some("join the lists of a list into one with `List.flat(lists)`"));
    assert_eq!(hint("flat").as_deref(), Some("join the lists of a list into one with `List.flat(lists)`"));
    assert_eq!(hint("List.reversed").as_deref(), Some("turn a list around with `List.reverse(list)`"));
    assert_eq!(hint("list.skip").as_deref(), Some("leave out the first members of a list with `List.drop(list, count)`"));
    assert_eq!(hint("List.limit").as_deref(), Some("keep the first members of a list with `List.take(list, count)`"));
    assert_eq!(hint("List.pairwise").as_deref(), Some("pair each member of a list with the next with `List.windowBy2(list)`"));
    assert_eq!(hint("List.sliding").as_deref(), Some("slide a window over a list with `List.window(list, size)`"));
    assert_eq!(hint("List.chunked").as_deref(), Some("cut a list into pieces of a size with `List.sizedChunk(list, size)`"));
    assert_eq!(hint("List.interpose").as_deref(), Some("put a value between the members of a list with `List.intersperse(list, between)`"));
    assert_eq!(hint("List.replicate").as_deref(), Some("build a list of one value repeated with `List.repeat(value, times)`"));
}

/// The text built ins modelled on Gleam's `string`: each spelled as another
/// language spells it is answered with the one it means, and a word another
/// namespace's built in also answers is read in the namespace written.
#[test]
fn a_wrong_spelling_of_a_text_built_in_is_answered_with_the_one_it_means() {
    use super::table::meant;
    let hint = |written: &str| meant(written).map(|m| m.hint());
    assert_eq!(hint("Text.starts_with").as_deref(), Some("did you mean `Text.startsWith`?"));
    assert_eq!(hint("string.trim_start").as_deref(), Some("did you mean `Text.trimStart`?"));
    assert_eq!(hint("Text.toCodepoints").as_deref(), Some("did you mean `Text.toCodePoints`?"));
    assert_eq!(hint("Text.replace").as_deref(), Some("replace every match in a text with `Text.replaceAll(text, each, with)`"));
    assert_eq!(hint("string.replace").as_deref(), Some("replace every match in a text with `Text.replaceAll(text, each, with)`"));
    assert_eq!(hint("Text.fromCodepoints").as_deref(), Some("make a text from its code points with `Text.fromCodePoint(numbers)`"));
    assert_eq!(hint("string.from_utf_codepoints").as_deref(), Some("make a text from its code points with `Text.fromCodePoint(numbers)`"));
    assert_eq!(hint("string.to_utf_codepoints").as_deref(), Some("list the code points of a text with `Text.toCodePoints(text)`"));
    assert_eq!(hint("Text.capitalize").as_deref(), Some("upper case the first character of a text and lower case the rest with `Text.capitalise(text)`"));
    assert_eq!(hint("Text.charAt").as_deref(), Some("take the first character of a text with `Text.first(text)`, or the last with `Text.last(text)`, or a list's member at a place with `xs[i]`"));
    assert_eq!(hint("Text.substring").as_deref(), Some("take the part of a text from a start up to, not including, an end with `Text.slice(text, start, end?)`"));
    assert_eq!(hint("Text.padLeft").as_deref(), Some("pad the start of a text to a length with `Text.padStart(text, length, pad)`"));
    assert_eq!(hint("Text.rjust").as_deref(), Some("pad the start of a text to a length with `Text.padStart(text, length, pad)`"));
    assert_eq!(hint("Text.ljust").as_deref(), Some("pad the end of a text to a length with `Text.padEnd(text, length, pad)`"));
    assert_eq!(hint("Text.lstrip").as_deref(), Some("remove the whitespace at the start of a text with `Text.trimStart(text)`"));
    assert_eq!(hint("Text.trimRight").as_deref(), Some("remove the whitespace at the end of a text with `Text.trimEnd(text)`"));
    assert_eq!(hint("Text.hasPrefix").as_deref(), Some("test whether a text starts with another with `Text.startsWith(text, prefix)`"));
    assert_eq!(hint("Text.graphemes").as_deref(), Some("list the characters of a text with `Text.toGraphemes(text)`"));
    // A word two namespaces answer is read in the one written.
    assert_eq!(hint("Text.reversed").as_deref(), Some("turn a text around with `Text.reverse(text)`"));
    assert_eq!(hint("List.reversed").as_deref(), Some("turn a list around with `List.reverse(list)`"));
    // JavaScript's `substr` takes a length where `Text.slice` takes an end, so no edit renames it.
    assert!(meant("Text.substring").is_some_and(|m| m.takes(3)));
    assert!(meant("Text.substr").is_some_and(|m| !m.takes(3)));
}

/// Gleam's `uri` module and JavaScript's and Python's words for the URL
/// built ins each name the one that does the job.
#[test]
fn a_wrong_spelling_of_a_url_built_in_is_answered_with_the_one_it_means() {
    use super::table::meant;
    let hint = |written: &str| meant(written).map(|m| m.hint());
    assert_eq!(hint("Url.percent_encode").as_deref(), Some("did you mean `Url.percentEncode`?"));
    assert_eq!(hint("uri.percent_decode").as_deref(), Some("did you mean `Url.percentDecode`?"));
    assert_eq!(hint("uri.parse_query").as_deref(), Some("did you mean `Url.parseQuery`?"));
    assert_eq!(hint("uri.path_segments").as_deref(), Some("did you mean `Url.pathSegments`?"));
    // Gleam's `string` is this language's `text`, so `to_string` is the same name as `toText`.
    assert_eq!(hint("uri.query_to_string").as_deref(), Some("did you mean `Url.queryToText`?"));
    assert_eq!(hint("uri.to_string").as_deref(), Some("did you mean `Url.toText`?"));
    assert_eq!(hint("Url.toString").as_deref(), Some("did you mean `Url.toText`?"));
    assert_eq!(hint("encodeURIComponent").as_deref(), Some("percent encode a text with `Url.percentEncode(text)`"));
    assert_eq!(hint("decodeURIComponent").as_deref(), Some("percent decode a text with `Url.percentDecode(text)`"));
    assert_eq!(hint("urlparse").as_deref(), Some("read a URL into its parts with `Url.parse(text)`"));
    assert_eq!(hint("urljoin").as_deref(), Some("resolve a relative URL against a base with `Url.merge(base, relative)`"));
    assert_eq!(hint("urlencode").as_deref(), Some("write key and value pairs as a query with `Url.queryToText(pairs)`"));
    // A word that two namespaces hold is read in the one written.
    assert_eq!(hint("Number.to_string").as_deref(), Some("did you mean `Number.toText`?"));
    assert_eq!(hint("bool.to_string").as_deref(), Some("did you mean `Boolean.toText`?"));
}

/// JavaScript's, Python's and Gleam's words for drawing at random each name
/// the built in that does the job; one whose arguments mean something else
/// (`randint(low, high)`) names it with no edit.
#[test]
fn a_wrong_spelling_of_a_random_built_in_is_answered_with_the_one_it_means() {
    use super::table::meant;
    let hint = |written: &str| meant(written).map(|m| m.hint());
    let draw = "draw a whole number at random with `Number.random(max)`";
    let pick = "pick members of a list at random with `List.sample(list, count)`";
    assert_eq!(hint("Math.random").as_deref(), Some(draw));
    assert_eq!(hint("random").as_deref(), Some(draw));
    assert_eq!(hint("randint").as_deref(), Some(draw));
    assert_eq!(hint("randrange").as_deref(), Some(draw));
    assert_eq!(hint("Number.randomInt").as_deref(), Some(draw));
    assert_eq!(hint("rand").as_deref(), Some(draw));
    assert_eq!(hint("int.random").as_deref(), Some(draw));
    assert_eq!(hint("float.random").as_deref(), Some(draw));
    assert_eq!(hint("List.random").as_deref(), Some(pick));
    assert_eq!(hint("random.choice").as_deref(), Some(pick));
    assert_eq!(hint("choice").as_deref(), Some(pick));
    assert_eq!(hint("shuffle").as_deref(), Some("did you mean `List.shuffle`?"));
    assert_eq!(hint("random.shuffle").as_deref(), Some("did you mean `List.shuffle`?"));
    assert_eq!(hint("list.sample").as_deref(), Some("did you mean `List.sample`?"));
    assert_eq!(hint("random.sample").as_deref(), Some("did you mean `List.sample`?"));
    assert!(meant("randint").is_some_and(|m| !m.takes(2)));
    assert!(meant("choice").is_some_and(|m| !m.takes(1)));
    assert!(meant("randrange").is_some_and(|m| m.takes(1)));
    assert_eq!(
        super::table::other_form("number.random", 0),
        Some("it draws from 0 up to, not including, `max`, and a fraction is `Number.random(1000000) / 1000000`")
    );
}

fn program(source: &str) -> crate::ast::Program {
    crate::stmt::parse_program(source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// The program with its spelling findings set aside, as JSON.
fn statements(source: &str) -> Value {
    serde_json::to_value(&program(source).statements).unwrap()
}

fn spelling(source: &str) -> Vec<(String, String)> {
    program(source).spelling.into_iter().map(|f| (f.message, f.fix.map(|f| f.edits[0].text.clone()).unwrap_or_default())).collect()
}

#[test]
fn adapter_setup_is_connect() {
    let new = "import { `@lf/attio` as attio } from adapters\nimport { acme_main as acme } from credentials\ncrm = connect attio using acme { dryRun: true }\ninbox = connect email\n";
    let old = "import { attio } from adapters\nimport { acme_main as acme } from credentials\ncrm = attio(credentials: acme, dry_run: true)\ninbox = email()\n";
    assert!(program(new).spelling.is_empty(), "{:?}", program(new).spelling);
    let (n, o) = (statements(new), statements(old));
    assert_eq!(n.pointer("/0/names/0/name"), o.pointer("/0/names/0/name"));
    assert_eq!(n.pointer("/2/value/construct/callee"), o.pointer("/2/value/construct/callee"));
    let args = |v: &Value| v.pointer("/2/value/construct/args").unwrap().as_array().unwrap().iter().map(|a| (a["name"].clone(), a["value"]["raw"].clone())).collect::<Vec<_>>();
    assert_eq!(args(&n), args(&o));
    assert_eq!(n.pointer("/3/value/construct/callee"), Some(&serde_json::json!("email")));
    let refused = spelling(old);
    assert_eq!(refused[0].1, "connect attio using acme { dryRun: true }");
}

#[test]
fn declarations_conditions_and_errors() {
    assert_eq!(
        spelling("movement f() {\n  if x != null {\n    y = 1\n  }\n}\n"),
        vec![
            ("a declaration is a `function`".to_string(), "function".to_string()),
            ("an `if` condition is parenthesised: `if (…) {`".to_string(), "(".to_string()),
        ]
    );
    assert!(spelling("function f() {\n  if (x != null && y) {\n    fail(\"no\")\n  } else if (z) {\n  }\n}\n").is_empty());
}

#[test]
fn until_takes_its_cadence_as_a_setting() {
    let new = "function f(a: <number>) {\n  await until(a > 1, { every: 1h })\n}\n";
    let old = "movement f(a: <number>) {\n  await until(a > 1, every: 1h)\n}\n";
    assert!(program(new).spelling.is_empty());
    assert_eq!(serde_json::to_value(&program(new).statements).unwrap().pointer("/0/body/0/await/source/every/raw"), Some(&serde_json::json!("1h")));
    assert_eq!(spelling(old)[1].1, "{ every: 1h }");
}

#[test]
fn bang_binds_as_typescript_s_unary_operator() {
    // `!` takes the operand beside it; `NOT` reaches over the comparison.
    assert_eq!(lowered("!a == b"), lowered("(NOT a) == b"));
    assert_eq!(lowered("!a && b"), lowered("NOT a AND b"));
    assert_eq!(lowered("!x.done"), lowered("NOT x.done"));
    // The text whose reading changed is refused; the fix writes out the old reading.
    let f = findings("!a == b");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].edits.as_ref().unwrap()[0].text, "!(a == b)");
    assert_eq!(lowered(&upgraded("!a == b")), lowered("NOT a == b"));
    assert_eq!(upgraded("!a + 1 > b && c"), "!(a + 1 > b) && c");
    assert_eq!(lowered(&upgraded("!!a == b")), lowered("NOT NOT a == b"));
    assert_eq!(lowered(&upgraded("!a IS <crm-[:People]->>")), lowered("NOT a IS <crm-[:People]->>"));
    // Written with the parentheses either way, or with nothing for `!` to reach: clean.
    for clean in ["(!a) == b", "!(a == b)", "!a && b", "f(!a, b == c)", "Text.includes(x, \"y\") == !b"] {
        assert!(findings(clean).is_empty(), "{clean}: {:?}", findings(clean));
    }
    // `NOT` keeps its reach (it is refused as a spelling, its fix `!(…)`).
    assert_eq!(upgraded("NOT a == b"), "!(a == b)");
}

#[test]
fn fail_is_the_error_statement() {
    let new = program("function f() {\n  fail(\"no\")\n}\n");
    assert!(new.spelling.is_empty(), "{:?}", new.spelling);
    let (n, o) = (serde_json::to_value(&new.statements).unwrap(), statements("movement f() {\n  ERROR(\"no\")\n}\n"));
    assert!(n.pointer("/0/body/0").is_some(), "{n}");
    assert_eq!(n.pointer("/0/body/0").map(|s| s.as_object().unwrap().keys().cloned().collect::<Vec<_>>()), o.pointer("/0/body/0").map(|s| s.as_object().unwrap().keys().cloned().collect::<Vec<_>>()));
    assert_eq!(spelling("function f() {\n  ERROR(\"no\")\n}\n"), vec![("the retired spelling `ERROR` is written `fail`".to_string(), "fail".to_string())]);
}

#[test]
fn a_block_closure_inside_an_expression_is_read_for_old_spellings() {
    // The `if` condition is an expression slot; the statements of the block
    // closure inside it are read by the statement grammar only when the
    // nested call is (long after the parse).
    let source = "function go(xs) {\n  if (count(filter(xs, (r) => {\n    return LENGTH(r) > 0\n  })) > 0) {\n    y = 1\n  }\n}\n";
    let found = program(source).spelling;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].message, "the retired spelling `LENGTH` is written `Text.length`");
    assert_eq!((found[0].span.start.line, found[0].span.start.col), (3, 12));
    // Nested a level deeper, and placed in the file.
    let deeper = "function go(xs) {\n  n = Text.length(Text.trim(f(xs, (r) => {\n    m = Text.trim(g((s) => {\n      return UPPER(s)\n    }))\n    return m\n  })))\n}\n";
    let found = program(deeper).spelling;
    assert_eq!(found.iter().map(|f| (f.span.start.line, f.span.start.col)).collect::<Vec<_>>(), vec![(4, 14)], "{found:?}");
    // A block closure the statement grammar reads at once (a call written
    // as a statement) is reported once, not again through its slot.
    let statement = "function go(xs) {\n  ys = map(xs, (r) => {\n    return UPPER(r)\n  })\n}\n";
    assert_eq!(program(statement).spelling.len(), 1);
}

#[test]
fn a_pdf_is_the_pdf_plugin_s() {
    for text in ["File.from(content, \"pdf\")", "FILE(content, \"pdf\")"] {
        let found = findings(text);
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        assert!(found[0].message.contains("@lf/pdf"), "{text}: {found:?}");
        assert_eq!(found[0].edits.as_ref().unwrap()[0].text, "pdf.render(content)");
        assert!(!found[0].safe, "{text}: the import is the program's to add");
    }
}

/// A block head's hops are read for old spellings as a walk in a slot is,
/// each finding placed in the file; the head's JSON keeps its keys, and its
/// probe lowers an old walk word as the current spelling (what the engine
/// walks).
#[test]
fn a_block_head_is_read_for_old_spellings_as_a_walk_in_a_slot() {
    let walk = "co-[o:Orders WHERE o.Note == \"é😀\" && LOWER(o.Note) == \"a\"\n    && TRIM(o.Note) == \"b\"]->";
    let slot = format!("function go() {{\n  x = {walk}\n}}\n");
    let head = format!("function go() {{\n  {walk} {{\n    y = 1\n  }}\n}}\n");
    let listen = format!("listen to {walk} fire T {{\n  return 1\n}}\n");
    let placed = |source: &str| program(source).spelling.into_iter().map(|f| (f.message, f.span.start.line, f.span.start.col, f.fix.map(|f| f.edits[0].text.clone()))).collect::<Vec<_>>();
    let in_slot = placed(&slot);
    assert_eq!(in_slot.len(), 2, "{in_slot:?}");
    // The walk starts at column 7 in the slot, 3 in the block, 11 in the
    // listen (a line higher); its second line is the same in each.
    let shifted = |lines: usize, by: isize| -> Vec<_> {
        in_slot.iter().map(|(m, l, c, f)| (m.clone(), l - lines, if *l == 2 { c.saturating_add_signed(by) } else { *c }, f.clone())).collect()
    };
    assert_eq!(placed(&head), shifted(0, -4));
    assert_eq!(placed(&listen), shifted(1, 4));
    // Columns count UTF-16 units: `é😀` is three.
    assert_eq!(in_slot[0].2, 45, "{in_slot:?}");
    // The head's JSON: root, hops and span, as before.
    let json = statements("function go() {\n  co-[o:Orders WHERE Text.lower(o.Note) == \"a\"]-> {\n    y = 1\n  }\n}\n");
    let head = json.pointer("/0/body/0/block/head").unwrap_or_else(|| panic!("{json}"));
    assert_eq!(head.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), ["hopsRaw", "root", "span"], "{head}");
    assert_eq!(lowered("co-[o:Orders WHERE LOWER(o.Note) == \"a\"]->.`p`"), lowered("co-[o:Orders WHERE Text.lower(o.Note) == \"a\"]->.`p`"));
}

/// Inside walk brackets list membership is the call, as outside them:
/// `CONTAINS` is retired (the checker picks the call by the operand's type),
/// and so is a value `IN` a field of the hop's record, whose fix reads into
/// the same tree.
#[test]
fn membership_inside_walk_brackets_is_the_call() {
    for current in [
        "crm-[x:Companies WHERE List.includes(x.Labels, \"u\")]->",
        "crm-[x:Companies WHERE Text.includes(x.Subject, \"s\")]->",
        "crm-[x:Companies WHERE x.Stage IN [\"a\", \"b\"]]->",
        "crm-[x:Companies WHERE NOT List.includes(x.Labels, \"u\")]->",
    ] {
        assert!(findings(current).is_empty(), "{current}: {:?}", findings(current));
    }
    let contains = findings("crm-[x:Companies WHERE x.Labels CONTAINS \"u\"]->");
    assert_eq!(contains.len(), 1, "{contains:?}");
    assert_eq!(contains[0].message, "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text and `List.includes(xs, v)` for a list");
    assert!(contains[0].edits.is_none() && !contains[0].safe);
    // `IN` keeps one shape: a field of the hop's record on the left, bare or
    // read on through, against a list that reads nothing off that record.
    for kept in [
        "crm-[x:Companies WHERE x.Stage IN [\"a\", \"b\"]]->",
        "crm-[x:Companies WHERE x.Meta.Stage IN [\"a\", \"b\"]]->",
        "crm-[x:Companies WHERE x.Stage IN stages]->",
        "crm-[y:Orgs]->-[x:Companies WHERE x.Stage IN y.Stages]->",
    ] {
        assert!(findings(kept).is_empty(), "{kept}: {:?}", findings(kept));
    }
    // Every other is retired once, with no fix: whether the right side is a
    // list or text is the checker's to say (typed_spelling `membership`).
    for old in [
        "crm-[x:Companies WHERE \"u\" IN x.Labels]->",
        "crm-[x:Companies WHERE \"u\" IN x.Meta.Labels]->",
        "crm-[y:Orgs]->-[x:Companies WHERE \"u\" IN y.Labels]->",
        "crm-[x:Companies WHERE \"u\" IN labels]->",
        "crm-[x:Companies WHERE msg.kind IN [\"a\", \"b\"]]->",
        "crm-[x:Companies WHERE x.Name IN x.Tags]->",
        "crm-[x:Companies WHERE NOT (\"u\" IN x.Labels) AND x.Stage == \"Won\"]->",
        // A walk nested in the WHERE is read by its own hops, once.
        "crm-[x:Companies WHERE exists(x-[t:Team WHERE \"u\" IN t.Tags]->)]->",
    ] {
        let found = findings(old);
        assert_eq!(found.len(), 1, "{old}: {found:?}");
        assert_eq!(found[0].message, "the retired spelling `IN` is written `List.includes(xs, v)` for a list and `Text.includes(t, v)` for text");
        assert!(found[0].edits.is_none() && !found[0].safe, "{old}");
    }
    // Outside walk brackets the two retirements read as one family.
    assert_eq!(findings("x CONTAINS \"pdf\"")[0].message, "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text and `List.includes(xs, v)` for a list");
    assert_eq!(findings("v IN xs")[0].message, "the retired spelling `IN` is written `List.includes(xs, v)` for a list and `Text.includes(t, v)` for text");
}
