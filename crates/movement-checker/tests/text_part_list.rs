//! 0.17: a list is not written into text. A part of an interpolated text
//! that is a list (`"Tags: ${tags}"`), or may be one (a union with a list
//! arm), is refused at the part (MOV_TEXT_PART_LIST), and `Text.concat`
//! given a list draws the same refusal, as the two lower to one tree. The
//! remedy is `Text.join` of the part, joined by a comma as the text wrote
//! it. The fix, two insertions around the part, is offered only where the
//! join writes what the text wrote for every value the type allows
//! (movement-engine embed::text_part_list): members that are text and never
//! absent, in a list that comes in order. A single value, and a value the
//! checker cannot type, are written as before.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::*;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text","Scores":{"kind":"list","of":"number"},"Tags":{"kind":"list","of":"text"},
    "MaybeTags":{"kind":"maybeAbsent","of":{"kind":"list","of":"text"}},"Status":{"kind":"enum","options":["open","paid"]}},"edges":{}}},
  "collections":{"Orders":{"target":"Order","listenable":true,"delivery":"connection"}},
  "writableRoots":{"Orders":{"fields":{"Note":"text"},"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{"note":{"args":["text"],"requiredArgs":["text"],"argTypes":{"text":"text"},"output":{"kind":"value","type":"text"}}}}"#;

const P: &str = "o: <co-[:Orders]->>, t: <text>, n: <number>, xs: <number[]>, ys: <text[]>, bs: <boolean[]>, ds: <date[]>, dts: <datetime[]>, ls: <text[][]>, rs: <{ a: number }[]>, j: <json>, flag: <boolean>, day: <date>, stamp: <datetime>";

fn src(body: &str) -> String {
    format!("import {{ shop }} from adapters\nimport {{ note }} from plugins\nco = connect shop\nfunction go({P}) {{\n{body}\n  return 1\n}}\n")
}

fn told_of(source: &str) -> Vec<Diagnostic> {
    let found = check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found.into_iter().filter(|d| !UNRELATED.contains(&d.code.as_str()) && d.severity != Some(movement_checker::Severity::Info)).collect()
}

fn said(body: &str) -> Vec<Diagnostic> {
    told_of(&src(body))
}

fn codes(body: &str) -> Vec<String> {
    said(body).into_iter().map(|d| d.code).collect()
}

/// The one diagnostic `body` draws.
fn refused(body: &str) -> Diagnostic {
    let found = said(body);
    assert_eq!(found.len(), 1, "{body}: {found:#?}");
    found.into_iter().next().unwrap()
}

/// `body` with every diagnostic's fix made, as one upgrade pass makes them.
fn fixed(body: &str) -> String {
    let source = src(body);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut starts = vec![0usize];
    starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
    let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
    for d in said(body) {
        for e in d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"))["edits"].as_array().unwrap() {
            edits.push((offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap().to_string()));
        }
    }
    edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
    let mut units = units;
    for (from, to, text) in edits {
        units.splice(from..to, text.encode_utf16());
    }
    let whole = String::from_utf16(&units).unwrap();
    let head = src("");
    let (start, end) = (head.find(") {\n").unwrap() + 4, "\n  return 1\n}\n".len());
    whole[start..whole.len() - end].to_string()
}

/// Each call `message` prints, substituted for the part after `before`:
/// clean. The number printed.
fn printed_calls_check_clean(message: &str, before: &str) -> usize {
    places::printed_calls_check_clean_in(message, before, "…", &|body| told_of(&src(body)))
}

const LEAD: &str = "A list is not written into text, and this part is a list";

#[test]
fn a_list_part_is_refused_with_the_join_to_write() {
    let body = "  s = \"Tags: ${ys}\"";
    let d = refused(body);
    assert_eq!(d.code, "MOV_TEXT_PART_LIST");
    assert_eq!(d.message, format!("{LEAD}: join it first — `Text.join(ys, \",\")`"));
    assert!(is_safe(&d));
    let after = fixed(body);
    assert_eq!(after, "  s = \"Tags: ${Text.join(ys, \",\")}\"");
    assert_eq!(said(&after), vec![]);
    assert_eq!(printed_calls_check_clean(&d.message, ""), 1);
    // The diagnostic is at the part.
    assert_eq!((d.span.start.line, d.span.start.col, d.span.end.col), (5, 16, 18));
}

/// Each kind of list: the message, whether a fix is offered and unasked,
/// and the program after it.
#[test]
fn each_kind_of_list_is_refused_by_what_its_members_are() {
    for (body, message, after) in [
        // An option counts as text; a list that may itself be absent is
        // joined as it is (absent, the text wrote nothing, the join writes
        // empty text).
        ("  s = \"${o.Tags}\"", format!("{LEAD}: join it first — `Text.join(o.Tags, \",\")`"), Some("  s = \"${Text.join(o.Tags, \",\")}\"")),
        ("  s = \"${o.MaybeTags}\"", format!("{LEAD}: join it first — `Text.join(o.MaybeTags, \",\")`"), Some("  s = \"${Text.join(o.MaybeTags, \",\")}\"")),
        ("  s = \"${[o.Status]}\"", format!("{LEAD}: join it first — `Text.join([o.Status], \",\")`"), Some("  s = \"${Text.join([o.Status], \",\")}\"")),
        ("  s = \"${co-[q:Orders ORDER BY q.Amount]->.Note}\"", format!("{LEAD}: join it first — `Text.join(co-[q:Orders ORDER BY q.Amount]->.Note, \",\")`"), Some("  s = \"${Text.join(co-[q:Orders ORDER BY q.Amount]->.Note, \",\")}\"")),
        // Members that may be absent: the text wrote one as empty text.
        ("  zs = [t, null]\n  s = \"${zs}\"", format!("{LEAD}: join it first — `Text.join(zs, \",\")`; the text wrote an absent member as empty text, where `Text.join` skips it"), None),
        ("  s = \"${[t, Text.regexExtract(t, \"a\")]}\"", format!("{LEAD}: join it first — `Text.join([t, Text.regexExtract(t, \"a\")], \",\")`; the text wrote an absent member as empty text, where `Text.join` skips it"), None),
        // Through a name bound to the literal, the member that may be absent
        // is still read.
        ("  zs = [t, Text.regexExtract(t, \"a\")]\n  s = \"${zs}\"", format!("{LEAD}: join it first — `Text.join(zs, \",\")`; the text wrote an absent member as empty text, where `Text.join` skips it"), None),
        ("  zs = [Text.regexExtract(t, \"a\"), ...ys]\n  s = \"${zs}\"", format!("{LEAD}: join it first — `Text.join(zs, \",\")`; the text wrote an absent member as empty text, where `Text.join` skips it"), None),
        // Members of another type: each written as text first, no fix.
        ("  s = \"${xs}\"", format!("{LEAD}: join it first — `Text.join(map(xs, (x) => Number.toText(x)), \",\")`"), None),
        ("  s = \"${bs}\"", format!("{LEAD}: join it first — `Text.join(map(bs, (x) => Boolean.toText(x)), \",\")`"), None),
        ("  s = \"${ds}\"", format!("{LEAD}: join it first — `Text.join(map(ds, (x) => Date.format(x, \"YYYY-MM-DD\")), \",\")`"), None),
        ("  s = \"${dts}\"", format!("{LEAD}: join it first — `Text.join(map(dts, (x) => DateTime.toIso(x)), \",\")`"), None),
        ("  s = \"${o.Scores}\"", format!("{LEAD}: join it first — `Text.join(map(o.Scores, (x) => Number.toText(x)), \",\")`"), None),
        ("  s = \"${co-[q:Orders ORDER BY q.Amount]->.Amount}\"", format!("{LEAD}: join it first — `Text.join(map(co-[q:Orders ORDER BY q.Amount]->.Amount, (x) => Number.toText(x)), \",\")`"), None),
        // A mixture of plain values, each written out; lists, which are not.
        ("  s = \"${[n, t]}\"", format!("{LEAD}; this list's members are number | text: convert them first; this writes text, numbers, booleans and dates as their text, and an absent member as empty text; it is not for records or lists — `Text.join(map([n, t], (x) => \"${{x}}\"), \",\")`"), None),
        ("  s = \"${ls}\"", format!("{LEAD}; this list's members are text[]: write each as text first, then join them with `Text.join`"), None),
        // Through a name bound to an ordered walk read: joined, as in place.
        ("  ns = co-[q:Orders ORDER BY q.Amount]->.Note\n  s = \"${ns}\"", format!("{LEAD}: join it first — `Text.join(ns, \",\")`"), Some("  ns = co-[q:Orders ORDER BY q.Amount]->.Note\n  s = \"${Text.join(ns, \",\")}\"")),
        // No member at all.
        ("  s = \"${[]}\"", format!("{LEAD}: join it first — `Text.join([], \",\")`"), None),
    ] {
        let d = refused(body);
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_TEXT_PART_LIST", message.as_str()), "{body}");
        let before = body.rsplit_once('\n').map_or("", |(b, _)| b);
        let before = if before.is_empty() { String::new() } else { format!("{before}\n") };
        printed_calls_check_clean(&d.message, &before);
        match after {
            Some(after) => {
                assert!(is_safe(&d), "{body}");
                assert_eq!(fixed(body), after, "{body}");
                assert_eq!(said(after), vec![], "{after}");
            }
            None => assert!(d.fix.is_none(), "{body}"),
        }
    }
    // In no particular order: the join is refused until it is ordered, and
    // the read off one record is the fix `--all` applies (tests/walk_parts.rs).
    let d = refused("  s = \"${co-[q:Orders]->.Note}\"");
    assert_eq!(d.message, format!("{LEAD}: it comes back in no particular order: where it holds one record, read the field off that one — `only(co-[q:Orders]->)?.Note`, which fails the run where there are more, so `listen-fire upgrade --all` applies it; otherwise order it first (`ORDER BY` on the hop it is read from), then join it with `Text.join`"));
    assert!(!is_safe(&d));
    assert_eq!(fixed("  s = \"${co-[q:Orders]->.Note}\""), "  s = \"${only(co-[q:Orders]->)?.Note}\"");
    assert_eq!(said("  s = \"${only(co-[q:Orders]->)?.Note}\""), vec![]);
}

/// A union with a list arm may be a list: refused, no fix and no call.
#[test]
fn a_part_that_may_be_a_list_is_refused() {
    let d = refused("  s = \"${n > 1 ? ys : t}\"");
    assert_eq!(d.code, "MOV_TEXT_PART_LIST");
    assert_eq!(d.message, "A list is not written into text, and this part is text | text[], which may be a list: write each kind of value it may be as text first, a list with `Text.join`");
    assert!(d.fix.is_none());
}

/// What the text rule refuses already keeps its one diagnostic.
#[test]
fn what_the_text_rule_refuses_keeps_its_own_diagnostic() {
    for (body, code) in [
        ("  s = \"${rs}\"", "MOV_JSON_OPAQUE"),
        ("  s = \"${j}\"", "MOV_JSON_OPAQUE"),
        ("  s = \"${co-[q:Orders]->}\"", "MOV_RECORD_NOT_A_VALUE"),
        ("  fl = File.from(\"a\", \"text\")\n  s = \"${fl}\"", "MOV_FILE_IN_TEXT"),
        // A list of files: the file rule's one diagnostic, not a list's.
        ("  fs = [File.from(\"a\", \"text\")]\n  s = \"${fs}\"", "MOV_FILE_IN_TEXT"),
        ("  s = \"${[File.from(\"a\", \"text\")]}\"", "MOV_FILE_IN_TEXT"),
        ("  g = (x: <number>) => x\n  s = \"${g}\"", "MOV_CLOSURE_NOT_DATA"),
    ] {
        assert_eq!(codes(body), vec![code], "{body}");
    }
}

#[test]
fn a_part_the_checker_cannot_type_is_written_as_today() {
    for body in ["  w = j.a\n  s = \"${w}\"", "  w = j.a\n  s = \"${map(w, (y) => y)}\"", "  w = j.a\n  s = \"a ${first(w)} b\""] {
        assert_eq!(said(body), vec![], "{body}");
    }
}

#[test]
fn a_single_value_part_is_written_as_today() {
    for body in [
        "  s = \"${n} ${flag} ${day} ${stamp} ${t}\"",
        "  s = \"${o.Status}\"",
        "  s = \"${Number.smallest(xs)}\"",
        "  s = \"${first(ys)}\"",
        "  s = \"${count(ys)} tags\"",
        "  s = \"${Text.join(ys, \", \")}\"",
        "  s = \"${n > 1 ? t : n}\"",
        "  s = \"${null}\"",
    ] {
        assert_eq!(said(body), vec![], "{body}");
    }
}

/// `Text.concat` given a list: the refusal an interpolated part draws, with
/// the same remedy and the same fix.
#[test]
fn text_concat_of_a_list_is_the_same_refusal() {
    for (list, before) in [("ys", ""), ("xs", ""), ("o.MaybeTags", ""), ("zs", "  zs = [t, null]\n"), ("ls", ""), ("[n, t]", ""), ("co-[q:Orders]->.Note", "")] {
        let part = refused(&format!("{before}  s = \"a${{{list}}}\""));
        let argument = refused(&format!("{before}  s = Text.concat(\"a\", {list})"));
        assert_eq!(argument.code, part.code, "{list}");
        let remedy = |m: &str, lead: &str| m.strip_prefix(lead).unwrap_or_else(|| panic!("{m}")).to_string();
        assert_eq!(remedy(&argument.message, "Text.concat takes text in every argument, and argument 2 is a list"), remedy(&part.message, LEAD), "{list}");
        assert_eq!((argument.fix.is_some(), is_safe(&argument)), (part.fix.is_some(), is_safe(&part)), "{list}");
    }
    assert_eq!(fixed("  s = Text.concat(\"a\", ys, t)"), "  s = Text.concat(\"a\", Text.join(ys, \",\"), t)");
    let d = refused("  s = Text.concat(\"a\", n > 1 ? ys : t)");
    assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_TEXT_PART_LIST", "Text.concat takes text in every argument, and argument 2 is text | text[], which may be a list: write each kind of value it may be as text first, a list with `Text.join`"));
}

/// The fix is two insertions around the part's expression, whatever it is
/// and whatever is written before it.
#[test]
fn the_fix_is_made_around_the_part_as_written() {
    for (body, after) in [
        ("  s = \"a ${Text.sort(ys)} b\"", "  s = \"a ${Text.join(Text.sort(ys), \",\")} b\""),
        ("  s = \"${n > 1 ? ys : o.Tags}\"", "  s = \"${Text.join(n > 1 ? ys : o.Tags, \",\")}\""),
        ("  s = \"${o.MaybeTags ?? o.Tags ?? ys}\"", "  s = \"${Text.join(o.MaybeTags ?? o.Tags ?? ys, \",\")}\""),
        ("  s = \"${(ys)}\"", "  s = \"${Text.join((ys), \",\")}\""),
        ("  s = \"${ys} and ${o.Tags}\"", "  s = \"${Text.join(ys, \",\")} and ${Text.join(o.Tags, \",\")}\""),
        ("  s = \"Tags:\n${ys}\n\"", "  s = \"Tags:\n${Text.join(ys, \",\")}\n\""),
        ("  s = \"héllo 🙂 ${ys}\"", "  s = \"héllo 🙂 ${Text.join(ys, \",\")}\""),
        ("  s = \"\\${ys} ${ys}\"", "  s = \"\\${ys} ${Text.join(ys, \",\")}\""),
        ("  s = \"${ ys }\"", "  s = \"${ Text.join(ys, \",\") }\""),
        // Nested: the inner text's part is refused; the outer part is text.
        ("  s = \"a ${\"b ${ys}\"}\"", "  s = \"a ${\"b ${Text.join(ys, \",\")}\"}\""),
    ] {
        assert_eq!(fixed(body), after, "{body}");
        assert_eq!(said(after), vec![], "{after}");
    }
    assert_eq!(codes("  s = \"${ys} and ${xs}\""), vec!["MOV_TEXT_PART_LIST", "MOV_TEXT_PART_LIST"]);
    // Over CRLF.
    let source = src("  s = \"Tags: ${ys}\"\r\n  u = \"${o.Tags}\"").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
    let found = told_of(&source);
    assert_eq!(found.len(), 2, "{found:#?}");
    let mut once = source.clone();
    for d in found.iter().rev() {
        once = applied(&once, d);
    }
    assert!(once.contains("  s = \"Tags: ${Text.join(ys, \",\")}\"\r\n  u = \"${Text.join(o.Tags, \",\")}\""), "{once}");
    assert_eq!(told_of(&once), vec![]);
}

/// A call the check hoists out of the slot is not quoted: no call printed,
/// and no fix.
#[test]
fn a_hoisted_part_prints_no_call() {
    let source = format!("import {{ shop }} from adapters\nimport {{ note }} from plugins\nco = connect shop\nfunction f(n: <number>) {{\n  return [\"a\"]\n}}\nfunction go({P}) {{\n  s = \"${{f(n)}}\"\n  return 1\n}}\n");
    let found = told_of(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, format!("{LEAD}: join it first, with `Text.join`"));
    assert!(found[0].fix.is_none());
}

/// Every place a text is written: one diagnostic, and the fix made checks
/// clean.
#[test]
fn a_list_part_is_refused_wherever_a_text_is_written() {
    for (place, body, after) in [
        ("slot", "  s = \"Tags: ${ys}\"", "  s = \"Tags: ${Text.join(ys, \",\")}\""),
        ("argument", "  s = Text.lower(\"Tags: ${ys}\")", "  s = Text.lower(\"Tags: ${Text.join(ys, \",\")}\")"),
        ("map closure", "  s = map(ls, (x) => \"Tags: ${x}\")", "  s = map(ls, (x) => \"Tags: ${Text.join(x, \",\")}\")"),
        ("fail", "  if (n > 1) {\n    fail(\"Tags: ${ys}\")\n  }", "  if (n > 1) {\n    fail(\"Tags: ${Text.join(ys, \",\")}\")\n  }"),
        ("plugin argument", "  r = note(\"Tags: ${ys}\")", "  r = note(\"Tags: ${Text.join(ys, \",\")}\")"),
        ("write field", "  v = write co-[:Orders]-> { Note: \"Tags: ${ys}\" }", "  v = write co-[:Orders]-> { Note: \"Tags: ${Text.join(ys, \",\")}\" }"),
        ("return", "  if (n > 1) {\n    return \"${ys}\"\n  }", "  if (n > 1) {\n    return \"${Text.join(ys, \",\")}\"\n  }"),
    ] {
        let d = refused(body);
        assert_eq!(d.code, "MOV_TEXT_PART_LIST", "{place}");
        assert!(is_safe(&d), "{place}");
        assert_eq!(fixed(body), after, "{place}");
        assert_eq!(said(after), vec![], "{place}: {after}");
    }
}

/// Inside walk brackets, in every place a walk is written (each block
/// head among them): the existing gate decides whether the fix is asked,
/// by whether it stops the WHERE being handed to the module.
#[test]
fn a_list_part_inside_walk_brackets_is_refused_in_every_place() {
    for (predicate, safe) in [("\"${o.Tags}\" == \"a,b\"", false), ("\"${o.Tags}\" == Text.lower(\"A,B\")", true)] {
        let walk = format!("co-[o:Orders WHERE {predicate}]->");
        for (place, source) in places(&walk) {
            let found: Vec<Diagnostic> = told(&source);
            assert_eq!(found.len(), 1, "{predicate} in a {place}: {found:#?}");
            let d = &found[0];
            assert_eq!(d.code, "MOV_TEXT_PART_LIST", "{place}");
            assert_eq!(is_safe(d), safe, "{predicate} in a {place}: {}", d.message);
            assert_eq!(d.message.ends_with("so `listen-fire upgrade --all` applies it"), !safe, "{place}: {}", d.message);
            let fixed = applied(&source, d);
            assert_eq!(fixed, source.replacen("${o.Tags}", "${Text.join(o.Tags, \",\")}", 1), "{place}");
            assert_eq!(told(&fixed), vec![], "{place}:\n{fixed}");
        }
    }
    // Members of another type: no closure can be written in brackets.
    for (place, source) in places("co-[o:Orders WHERE \"${o.Scores}\" == \"1,2\"]->") {
        let found = told(&source);
        assert_eq!(found.len(), 1, "{place}: {found:#?}");
        assert_eq!(found[0].message, format!("{LEAD}: join it first, with `Text.join`, each member written as text with `Number.toText`"), "{place}");
        assert!(found[0].fix.is_none(), "{place}");
    }
}

/// A list nested in an interpolated part inside another call's argument,
/// and a text's list part in a list that is itself a part.
#[test]
fn nested_interpolation_is_judged_part_by_part() {
    assert_eq!(codes("  s = \"${Text.lower(\"${ys}\")}\""), vec!["MOV_TEXT_PART_LIST"]);
    assert_eq!(fixed("  s = \"${Text.lower(\"${ys}\")}\""), "  s = \"${Text.lower(\"${Text.join(ys, \",\")}\")}\"");
    // A list of texts each holding a list part: the inner parts first, then
    // the list itself.
    assert_eq!(codes("  s = \"${[\"${ys}\"]}\""), vec!["MOV_TEXT_PART_LIST", "MOV_TEXT_PART_LIST"]);
}

/// The arithmetic remedy builds the text by interpolation, and never
/// interpolates a list.
#[test]
fn no_remedy_interpolates_a_list() {
    let d = refused("  s = ys + \"a\"");
    assert_eq!(d.code, "MOV_ARITH_NON_NUMERIC");
    assert_eq!(d.message, "An arithmetic operation requires numeric operands — the left side of '+' is text[] and the right side is text. Build the string with \"${…}\" interpolation instead, a list joined with `Text.join` first.");
    let d = refused("  s = t + \"a\"");
    assert!(d.message.ends_with("interpolation instead: \"${t}a\"."), "{}", d.message);
}

