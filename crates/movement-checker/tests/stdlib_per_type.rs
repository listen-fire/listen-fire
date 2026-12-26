//! 0.17 names each list fold for the type it works on: `Number.sum`,
//! `Number.average`, `Number.smallest`, `Number.largest` take a list of
//! numbers, and refuse a list whose members are anything else, or members
//! the checker does not know. The 0.16 `List.sum`, `List.avg`, `List.min`
//! and `List.max` are retired spellings, each refused by name
//! (MOV_V5_SPELLING) with the rewrite its argument's members allow.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text","Opt":{"kind":"maybeAbsent","of":"number"},
    "Scores":{"kind":"list","of":"number"},"Tags":{"kind":"list","of":"text"},"Status":{"kind":"enum","options":["open","paid"]},
    "Close":"date","At":"datetime","Dates":{"kind":"list","of":"date"}},"edges":{}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { shop } from adapters\nco = connect shop\nfunction go(t: <text>, n: <number>, j: <json>, xs: <number[]>, ys: <text[]>, bs: <boolean[]>, ds: <date[]>, dts: <datetime[]>, ls: <number[][]>, rs: <{ ys: number[] }[]>, jl: <json[]>, rows: <{ score: number, Name: text, Close: date, At: datetime, Done: boolean }[]>, flag: <boolean>, day: <date>, stamp: <datetime>, rec: <{ a: number }>) {\n";

/// What the message adds where the old call answered otherwise for a value
/// the type allows: the sort of numbers, of dates, and a date written as text.
const NAN_SORTED: &str = "; the old call compared a number field that holds text (an empty text, say) as text, and left a number that is not one (arithmetic past the largest number makes one) among the others, where `Number.sort` reads the text as a number and puts a number that is not one last, so `listen-fire upgrade --all` applies it";
const EMPTY_NUMBER_WRITTEN: &str = "; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it";
const EMPTY_BOOLEAN_WRITTEN: &str = "; the old call wrote a boolean field that holds an empty text as that empty text, where `Boolean.toText` writes \"false\", so `listen-fire upgrade --all` applies it";
const EMPTY_DATE_SORTED: &str = "; the old call put a date field that holds an empty text first, where `Date.sort` puts it after every date, so `listen-fire upgrade --all` applies it";
const EMPTY_DATE_WRITTEN: &str = "; the old call wrote a date field that holds an empty text as that empty text, where `Date.format` answers absent for it, so `listen-fire upgrade --all` applies it";

fn source(body: &str) -> String {
    format!("{HEAD}{body}\n  return 1\n}}\n")
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(body: &str) -> Vec<Diagnostic> {
    let source = source(body);
    // The read off the connection is warned as filtered here (hop_read.rs
    // pins that warning); these rows are about something else.
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").collect()
}

/// The errors and warnings `body` raises (no information).
fn told(body: &str) -> Vec<Diagnostic> {
    check(body).into_iter().filter(|d| d.severity != Some(Severity::Info)).collect()
}

fn errors(body: &str) -> Vec<(&'static str, String)> {
    told(body).into_iter().map(|d| (leak(d.code), d.message)).collect()
}

fn codes(body: &str) -> Vec<&'static str> {
    told(body).into_iter().map(|d| leak(d.code)).collect()
}

fn leak(code: String) -> &'static str {
    Box::leak(code.into_boxed_str())
}

/// The type the check gave `name`, bound in `body`, as a program writes it.
fn type_of(body: &str, name: &str) -> String {
    let source = source(body);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = source.lines().count() - 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

/// The one MOV_V5_SPELLING `body` raises.
fn refused(body: &str) -> Diagnostic {
    let mut found: Vec<Diagnostic> = check(body).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{body}: {found:?}");
    found.remove(0)
}

/// `body` with the fix's edits made, as `listen-fire upgrade` makes them:
/// lines and columns from 1, columns in UTF-16 units.
fn applied(body: &str, d: &Diagnostic) -> String {
    let fix = d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"));
    let source = source(body);
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut starts = vec![0usize];
    starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
    let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
    let mut edits: Vec<(usize, usize, &str)> = fix["edits"].as_array().unwrap().iter().map(|e| (offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap())).collect();
    edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
    let mut result = units;
    for (from, to, text) in edits {
        result.splice(from..to, text.encode_utf16());
    }
    let whole = String::from_utf16(&result).unwrap();
    whole.strip_prefix(HEAD).and_then(|rest| rest.strip_suffix("\n  return 1\n}\n")).unwrap_or_else(|| panic!("{whole}")).to_string()
}

/// What every remedy for members that are not numbers says before its code.
const CONVERT: &str = "convert them first; a member that does not read as a number is skipped";

/// The code each remedy a message prints is (`… — \`code\``, or one per type
/// of member: "for numbers \`a\`, for dates \`b\`"), where it prints any.
fn remedies_of(message: &str) -> Vec<String> {
    let Some((_, remedies)) = message.rsplit_once(" — ") else { return Vec::new() };
    remedies.split('`').skip(1).step_by(2).map(str::to_string).collect()
}

fn clean(body: &str) -> bool {
    told(body).is_empty()
}

const FOLDS: [(&str, &str); 4] = [("List.sum", "Number.sum"), ("List.avg", "Number.average"), ("List.min", "Number.smallest"), ("List.max", "Number.largest")];

/// What each fold's rename adds: the old call answered otherwise for an
/// absent member and for a member that is no number (the engine's
/// `the_number_folds_differ_from_the_old_folds_for_an_absent_member_and_a_number_that_is_not_one`).
fn fold_change(old: &str) -> &'static str {
    match old {
        "List.sum" | "SUM" => "; the old call added a member that is no number as 0 (arithmetic past the largest number makes one), and answered the sum of an infinity and its opposite as a number that is not one, where `Number.sum` answers absent for both, so `listen-fire upgrade --all` applies it",
        "List.avg" | "AVG" => "; the old call counted an absent member as 0 and in the divisor, and a member that is no number as 0, where `Number.average` skips an absent member and answers absent for a member that is no number, so `listen-fire upgrade --all` applies it",
        "List.min" | "MIN" => "; the old call read an absent member as 0, and answered a number that is not one where a member is no number, where `Number.smallest` skips an absent member and answers absent for a member that is no number, so `listen-fire upgrade --all` applies it",
        "List.max" | "MAX" => "; the old call read an absent member as 0, and answered a number that is not one where a member is no number, where `Number.largest` skips an absent member and answers absent for a member that is no number, so `listen-fire upgrade --all` applies it",
        other => panic!("not a fold: {other}"),
    }
}

#[test]
fn number_folds_check_numbers_and_refuse_the_rest() {
    assert_eq!(errors("  s = Number.sum([1, 2])"), vec![]);
    assert_eq!(
        errors("  s = Number.sum([\"a\"])"),
        vec![("MOV_BUILTIN_ARG_TYPE", format!("Number.sum takes a list of numbers, and this list's members are text: {CONVERT} — `map([\"a\"], (x) => Number.parse(x))`"))]
    );
    assert_eq!(codes("  s = Number.sum(j.items)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(
        errors("  s = Number.sum(j.items)")[0].1,
        format!("Number.sum takes a list of numbers, and the checker does not know what this list's members are: {CONVERT} — `map(j.items, (x) => Number.parse(x))`")
    );
    assert_eq!(type_of("  a = Number.average([1])", "a"), "number | null");
    assert_eq!(type_of("  s = Number.sum([1])", "s"), "number");
    // `List.max(xs) + 1` held its pin after the rename: the smallest and the
    // largest of an empty list are absent, so typed.
    for fold in ["Number.smallest", "Number.largest"] {
        assert_eq!(type_of(&format!("  m = {fold}(xs)"), "m"), "number | null", "{fold}");
        assert_eq!(codes(&format!("  m = {fold}(xs) + 1")), vec!["MOV_ABSENT_REQUIRED"], "{fold}");
    }
}

#[test]
fn the_member_rule_accepts_empty_options_and_walks_and_refuses_a_mix() {
    assert_eq!(errors("  s = Number.sum([])"), vec![]);
    assert_eq!(errors("  s = Number.sum(co-[o:Orders]->.Amount)"), vec![]);
    assert_eq!(errors("  s = Number.sum(xs)"), vec![]);
    let mixed = errors("  s = Number.sum([1, \"a\"])");
    assert_eq!(mixed.len(), 1, "{mixed:?}");
    assert_eq!(mixed[0].0, "MOV_BUILTIN_ARG_TYPE");
    assert!(mixed[0].1.contains("number | text"), "{}", mixed[0].1);
    // A name's own source stands in for `xs` in the remedy.
    assert_eq!(
        errors("  s = Number.sum(ys)"),
        vec![("MOV_BUILTIN_ARG_TYPE", format!("Number.sum takes a list of numbers, and this list's members are text: {CONVERT} — `map(ys, (x) => Number.parse(x))`"))]
    );
    // An option is text: a list of a field's options, mapped off its records.
    assert_eq!(
        errors("  orders = co-[o:Orders]->\n  s = Number.sum(map(orders, (o) => o.Status))")[0].1,
        format!("Number.sum takes a list of numbers, and this list's members are text: {CONVERT} — `map(map(orders, (o) => o.Status), (x) => Number.parse(x))`")
    );
    // A typed sort holds its members by the same rule: an empty literal,
    // options, a walk read and text are text; a mixture is refused.
    for list in ["[]", "co-[o:Orders]->.Note", "co-[o:Orders]->.Status", "ys", "[\"b\", \"a\"]"] {
        assert_eq!(errors(&format!("  s = Text.sort({list})")), vec![], "{list}");
    }
    assert_eq!(errors("  orders = co-[o:Orders]->\n  s = Text.sort(map(orders, (o) => o.Status))"), vec![]);
    let mixed = errors("  s = Text.sort([1, \"a\"])");
    assert_eq!(mixed.len(), 1, "{mixed:?}");
    assert_eq!(mixed[0].0, "MOV_BUILTIN_ARG_TYPE");
    assert!(mixed[0].1.contains("number | text"), "{}", mixed[0].1);
}

/// The engine skips an absent member, so a list that may hold one is a
/// list of numbers, however it was made.
#[test]
fn a_member_that_may_be_absent_is_accepted_by_every_route() {
    for (_, fold) in FOLDS {
        for arg in ["[1, null]", "map(ys, (y) => Number.parse(y))", "co-[o:Orders]->.Opt", "[null]"] {
            assert_eq!(errors(&format!("  s = {fold}({arg})")), vec![], "{fold}({arg})");
        }
        assert_eq!(errors(&format!("  orders = co-[o:Orders]->\n  s = {fold}(map(orders, (o) => o.Opt))")), vec![], "{fold}");
        assert_eq!(errors(&format!("  opts = co-[o:Orders]->.Opt\n  s = {fold}(opts)")), vec![], "{fold}");
    }
}

#[test]
fn every_fold_holds_its_members_to_numbers() {
    for (_, fold) in FOLDS {
        for (arg, members) in [("bs", "booleans"), ("ds", "dates"), ("ls", "number[]"), ("rs", "{ ys: number[] }"), ("co-[o:Orders]->.Note", "text"), ("co-[o:Orders]->.Status", "text")] {
            // No remedy where converting is no answer; a walk read of text is
            // a list of text, converted as any is. The function of the
            // family that takes the list is named.
            let sibling = match (fold, members) {
                ("Number.smallest", "dates") => "; `Date.earliest` takes such a list",
                ("Number.largest", "dates") => "; `Date.latest` takes such a list",
                _ => "",
            };
            let said = format!("{fold} takes a list of numbers, and this list's members are {members}{sibling}");
            let remedy = if arg.contains("->") { format!("{said}: convert them first; a member that does not read as a number is skipped — `map({arg}, (x) => Number.parse(x))`") } else { said };
            assert_eq!(errors(&format!("  s = {fold}({arg})")), vec![("MOV_BUILTIN_ARG_TYPE", remedy)], "{fold}({arg})");
        }
        assert_eq!(
            errors(&format!("  s = {fold}(5)")),
            vec![("MOV_BUILTIN_ARG_TYPE", format!("{fold}'s 'list' takes a list of numbers, and this is number — {fold}(list)"))],
            "{fold}"
        );
        assert_eq!(codes(&format!("  s = {fold}(t)")), vec!["MOV_BUILTIN_ARG_TYPE"], "{fold}");
        assert_eq!(codes(&format!("  s = {fold}(ys)")), vec!["MOV_BUILTIN_ARG_TYPE"], "{fold}");
    }
}

#[test]
fn a_walk_argument_is_summed_and_runs() {
    assert_eq!(errors("  s = Number.sum(co-[o:Orders]->.Amount)"), vec![]);
    assert_eq!(type_of("  s = Number.sum(co-[o:Orders]->.Amount)", "s"), "number");
    // A name bound to a walk read for a field is that walk's values.
    assert_eq!(errors("  amounts = co-[o:Orders]->.Amount\n  s = Number.sum(amounts)"), vec![]);
    assert_eq!(
        errors("  notes = co-[o:Orders]->.Note\n  s = Number.sum(notes)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sum takes a list of numbers, and this list's members are text: convert them first; a member that does not read as a number is skipped — `map(notes, (x) => Number.parse(x))`".into())]
    );
    let d = refused("  amounts = co-[o:Orders]->.Amount\n  m = List.min(amounts)");
    assert_eq!(applied("  amounts = co-[o:Orders]->.Amount\n  m = List.min(amounts)", &d), "  amounts = co-[o:Orders]->.Amount\n  m = Number.smallest(amounts)");
}

#[test]
fn the_canonical_spelling_of_an_old_fold_is_rewritten_alike() {
    let d = refused("  s = SUM([1, 2])");
    assert_eq!(d.message, format!("the retired spelling `SUM` of a list of numbers is written `Number.sum`{}", fold_change("SUM")));
    assert_eq!(applied("  s = SUM([1, 2])", &d), "  s = Number.sum([1, 2])");
    assert_eq!(applied("  s = List.sum([])", &refused("  s = List.sum([])")), "  s = Number.sum([])");
}

#[test]
fn the_old_folds_are_refused_with_their_rewrite() {
    let d = refused("  s = List.sum([1, 2])");
    assert_eq!(d.message, format!("the retired spelling `List.sum` of a list of numbers is written `Number.sum`{}", fold_change("List.sum")));
    assert!(!is_safe(&d));
    assert_eq!(applied("  s = List.sum([1, 2])", &d), "  s = Number.sum([1, 2])");
    assert_eq!(applied("  m = List.avg(xs)", &refused("  m = List.avg(xs)")), "  m = Number.average(xs)");
    assert_eq!(applied("  m = List.min(xs)", &refused("  m = List.min(xs)")), "  m = Number.smallest(xs)");
    assert_eq!(applied("  m = List.max(co-[o:Orders]->.Amount)", &refused("  m = List.max(co-[o:Orders]->.Amount)")), "  m = Number.largest(co-[o:Orders]->.Amount)");
    let text = refused("  s = List.sum([\"a\"])");
    assert!(text.fix.is_none());
    assert_eq!(
        text.message,
        format!("the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers, and this list's members are text: {CONVERT} — `Number.sum(map([\"a\"], (x) => Number.parse(x)))`")
    );
    assert_eq!(
        refused("  m = List.avg(ys)").message,
        format!("the retired spelling `List.avg` is replaced by `Number.average`, which takes a list of numbers, and this list's members are text: {CONVERT} — `Number.average(map(ys, (x) => Number.parse(x)))`")
    );
    // The smallest of text is the first of its sort, and the largest the
    // first of the sort the other way. No fix: the answer is text, where
    // the old call answered a number.
    let min = refused("  m = List.min([\"b\", \"a\"])");
    assert!(min.fix.is_none());
    assert_eq!(
        min.message,
        "the retired spelling `List.min` is replaced by `Number.smallest` for a list of numbers, `Date.earliest` for a list of dates or `DateTime.earliest` for a list of date and times, and this list's members are text: sort them and take the first — `first(Text.sort([\"b\", \"a\"]))`"
    );
    let max = refused("  m = List.max(ys)");
    assert!(max.fix.is_none());
    assert_eq!(
        max.message,
        "the retired spelling `List.max` is replaced by `Number.largest` for a list of numbers, `Date.latest` for a list of dates or `DateTime.latest` for a list of date and times, and this list's members are text: sort them and take the first — `first(Text.sort(ys, { order: \"desc\" }))`"
    );
    assert_eq!(
        refused("  m = List.min(bs)").message,
        "the retired spelling `List.min` is replaced by `Number.smallest` for a list of numbers, `Date.earliest` for a list of dates or `DateTime.earliest` for a list of date and times, and this list's members are booleans"
    );
    let unknown = refused("  m = List.max(j.items)");
    assert!(unknown.fix.is_none());
    assert_eq!(
        refused("  s = List.sum(j.items)").message,
        format!("the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers, and the checker does not know what this list's members are: {CONVERT} — `Number.sum(map(j.items, (x) => Number.parse(x)))`")
    );
}

// ── Review fixes ──

/// Every string a checker source writes, up to its tests: a message is
/// one of them, or is built from them.
fn literals(path: &std::path::Path, into: &mut Vec<(String, String)>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).unwrap() {
            literals(&entry.unwrap().path(), into);
        }
        return;
    }
    if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "tests.rs") {
        return;
    }
    let text = std::fs::read_to_string(path).unwrap();
    let code: String = text.split("#[cfg(test)]").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let raw = chars[i] == 'r' && chars.get(i + 1) == Some(&'#') && chars.get(i + 2) == Some(&'"');
        if chars[i] == '\'' && chars.get(i + 2) == Some(&'\'') {
            i += 3;
            continue;
        }
        if chars[i] == '\'' && chars.get(i + 1) == Some(&'\\') {
            i += 4;
            continue;
        }
        if chars[i] != '"' && !raw {
            i += 1;
            continue;
        }
        let mut literal = String::new();
        i += if raw { 3 } else { 1 };
        while i < chars.len() {
            if raw && chars[i] == '"' && chars.get(i + 1) == Some(&'#') {
                i += 2;
                break;
            }
            if !raw && chars[i] == '\\' {
                literal.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if !raw && chars[i] == '"' {
                i += 1;
                break;
            }
            literal.push(chars[i]);
            i += 1;
        }
        into.push((path.display().to_string(), literal));
    }
}

fn names_word(message: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    message.match_indices(word).any(|(at, _)| {
        !message[..at].chars().last().is_some_and(is_word) && !message[at + word.len()..].chars().next().is_some_and(|c| is_word(c) && c != '.')
    })
}

#[test]
fn no_message_offers_a_retired_name() {
    use movement_parser::surface::table::{SPELLINGS, spell_message};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    literals(&root.join("src"), &mut found);
    literals(&root.join("../movement-parser/src/surface"), &mut found);
    assert!(found.len() > 1000, "{} literals", found.len());
    let retired: Vec<_> = SPELLINGS.iter().filter(|s| s.retired).collect();
    for name in ["Text.from", "Date.from", "DateTime.from", "ai"] {
        assert!(retired.iter().any(|row| row.current == name), "{name} is held to this test as retired");
    }
    // `ai` is removed: only its own refusal names it.
    let removed = movement_checker::families::values::AI_REMOVED;
    // A retired core word (`sort`) is an English word too: it is named where
    // it is written as code, in quotes or called.
    let names_code = |message: &str, word: &str| {
        message.contains(&format!("`{word}`")) || message.contains(&format!("'{word}'")) || message.match_indices(&format!("{word}(")).any(|(at, _)| !message[..at].chars().last().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.'))
    };
    for (file, literal) in found.iter().filter(|(_, l)| l.contains(' ') && l.as_str() != removed) {
        let spelled = spell_message(literal);
        for row in &retired {
            // `Text.fromCodePoint` is a name of its own, not `Text.from` written.
            let names_dotted = || spelled.match_indices(row.current).any(|(at, _)| !spelled[at + row.current.len()..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'));
            let names_current = if row.current.contains('.') { names_dotted() } else { names_code(&spelled, row.current) };
            assert!(!names_current && !names_word(&spelled, row.canonical), "{file}: {literal:?} names {}", row.current);
        }
    }
    // The conversions' tree names are never written as a remedy's call:
    // they spell as the retired `Date.from` and `DateTime.from`.
    for (file, literal) in found.iter().filter(|(_, l)| l.contains(' ')) {
        for word in ["DATE(", "DATETIME(", "NUMBER("] {
            let called = literal.match_indices(word).any(|(at, _)| !literal[..at].chars().last().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.'));
            assert!(!called, "{file}: {literal:?} calls {word}…)");
        }
    }
    // The table holds `sort` and its tree names as retired.
    assert!(["sort", "SORT", "SORTBY"].iter().all(|w| movement_parser::surface::table::by_canonical(w).is_some_and(|row| row.retired)));
    // The two messages that named them, as a program meets them.
    let order = errors("  s = co-[o:Orders ORDER BY o.Scores]->");
    assert!(order.iter().any(|(_, m)| m.contains("(Number.smallest(…), Number.largest(…), first(…))")), "{order:?}");
    // `list.sum` is the retired name in the wrong letter case: its own
    // refusal and fix, never "did you mean `List.sum`".
    let d = refused("  s = list.sum(xs)");
    assert_eq!(d.message, format!("the retired spelling `list.sum` of a list of numbers is written `Number.sum`{}", fold_change("List.sum")));
    assert_eq!(applied("  s = list.sum(xs)", &d), "  s = Number.sum(xs)");
    assert_eq!(told("  s = list.sum(xs)").len(), 1);
    assert!(!refused("  s = list.sum(ys)").message.contains("List.sum"));
    for (old, _) in FOLDS {
        for d in check(&format!("  s = {old}(xs, xs)")) {
            assert!(!d.message.contains("'SUM'") && !d.message.contains("'List.sum'"), "{d:?}");
        }
    }
    // `Text.from` is refused by name and never offered: not in its own
    // rewrite's call, nor in a remedy, nor where the value it is given
    // calls it again.
    assert!(by_canonical_retired("TOSTRING") && by_canonical_retired("tostring"));
    for body in [
        "  s = Text.from(n)",
        "  s = Text.from(Text.from(n))",
        "  s = TOSTRING(TOSTRING(t))",
        "  s = Text.from(xs)",
        "  s = Text.from(j)",
        "  w = j.a\n  s = Text.from(w)",
        "  f = File.from(Text.from(n) == \"1\", \"text\")",
        "  f = File.from(2, \"text\")",
        "  if (n > 1) {\n    fail(Text.from(2) == \"2\")\n  }",
        "  s = co-[o:Orders WHERE Text.from(o.Amount) == \"5\"]->",
    ] {
        for d in check(body) {
            assert!(!d.message.contains("Text.from(") && !d.message.contains("TOSTRING(") && !d.message.contains("tostring("), "{body}: {d:?}");
        }
    }
    // The number's repair names its own function.
    let found = errors("  s = co-[o:Orders]->.Note\n  r = s ?? n");
    assert!(found.iter().all(|(_, m)| !m.contains("TOSTRING")), "{found:?}");
}

fn by_canonical_retired(name: &str) -> bool {
    movement_parser::surface::table::by_canonical(name).is_some_and(|row| row.retired)
}

/// The lists every agreement and remedy test runs over.
const LISTS: [&str; 25] = [
    "xs",
    "jl",
    "j",
    "[j]",
    "[1, j]",
    "ys",
    "[\"a\"]",
    "bs",
    "ds",
    "ls",
    "rs",
    "j.items",
    "[]",
    "[null]",
    "[1, null]",
    "[1, \"a\"]",
    "co-[o:Orders]->.Amount",
    "co-[o:Orders]->.Opt",
    "co-[o:Orders]->.Note",
    "map(ys, (y) => Number.parse(y))",
    "map(xs, (x) => x * 2)",
    "dts",
    "co-[o:Orders]->.Close",
    "co-[o:Orders]->.At",
    "map(ys, (y) => Date.parse(y))",
];

/// Every retired fold with each function that replaces it.
fn every_fold() -> Vec<(&'static str, &'static str)> {
    FOLDS.into_iter().chain(DATE_FOLDS.into_iter().flat_map(|(old, date, datetime)| [(old, date), (old, datetime)])).collect()
}

/// A new fold checks clean exactly where the retired one is renamed to it.
/// A list with no member present is every successor's empty answer, and is
/// renamed to the first.
#[test]
fn the_new_folds_and_the_retired_rewrite_agree_on_every_list() {
    for (old, new) in every_fold() {
        for list in LISTS {
            let d = refused(&format!("  s = {old}({list})"));
            let renamed_to = d.fix.as_ref().map(|f| f["edits"][0]["text"].as_str().unwrap().to_string());
            let empty = matches!(list, "[]" | "[null]");
            let agrees = renamed_to.as_deref() == Some(new) || (empty && renamed_to.is_some());
            assert_eq!(clean(&format!("  s = {new}({list})")), agrees, "{new}({list}) and {old}({list}): {renamed_to:?}");
        }
    }
}

/// Each remedy a message prints, put in the program, checks clean.
#[test]
fn every_remedy_printed_checks_clean() {
    let mut tried = 0;
    let folds = every_fold().into_iter().map(|(old, new)| (Some(old), new));
    let sorts = SORTS.into_iter().map(|sort| (None, sort));
    for (old, new) in folds.chain(sorts) {
        for list in LISTS {
            let messages: Vec<String> = told(&format!("  s = {new}({list})")).into_iter().map(|d| d.message).chain(old.map(|old| refused(&format!("  s = {old}({list})")).message)).collect();
            for message in messages {
                let remedies = remedies_of(&message);
                // No function reads inside a JSON value: no call is printed,
                // and nothing promises a construct that would give it a type.
                if ["jl", "j", "[j]", "[1, j]"].contains(&list) {
                    assert!(remedies.is_empty() && message.contains("members are JSON values") && message.contains("no function reads inside a JSON value") && !message.contains("given a type"), "{message}");
                }
                // A list of text has no smallest or largest of its own: it
                // is sorted (`List.min`, `List.max`).
                let sorted = message.contains("sort them and take the first — ");
                if !remedies.is_empty() && !sorted {
                    assert!(message.contains("convert them first; a member that does not read as ") || message.contains("convert them first; this writes text, numbers, booleans and dates as their text"), "{message}");
                }
                for remedy in remedies {
                    // The list is quoted as the program writes it.
                    let quoted = if sorted { remedy.starts_with(&format!("first(Text.sort({list}")) } else { remedy.contains(&format!("map({list},")) };
                    assert!(quoted, "{message}");
                    let body = if remedy.starts_with("map(") { format!("  s = {new}({remedy})") } else { format!("  s = {remedy}") };
                    assert_eq!(errors(&body), vec![], "{message}\n{body}");
                    tried += 1;
                }
            }
        }
    }
    // The call `Number.round(x, places)` is refused with, as written, where
    // its places are a number that is never absent; otherwise with no call.
    for (places, printed) in [
        ("2", true),
        ("n", true),
        ("n + 1", true),
        ("\"2\"", false),
        ("t", false),
        ("Number.average(xs)", false),
        ("j.places", false),
        // `Number.parse` answers absent for text that is no number.
        ("Number.parse(t)", false),
    ] {
        let body = format!("  s = Number.round(n * 3, {places})");
        let d = refused(&body);
        let remedy = d.message.rsplit_once('`').and_then(|(rest, _)| rest.rsplit_once('`')).map(|(_, code)| code.to_string());
        if !printed {
            assert_eq!(remedy, None, "{body}: {}", d.message);
            assert!(d.fix.is_none(), "{body}: {d:?}");
            continue;
        }
        let remedy = remedy.unwrap();
        assert_eq!(remedy, format!("Number.toPrecision(n * 3, {places})"));
        assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{}", d.message);
        tried += 1;
    }
    // A list's length is `count(xs)`, written over the argument as written;
    // where the argument cannot be quoted (a call the check hoists out of
    // the slot) no call is printed. Inside walk brackets the same.
    for list in ["ys", "xs", "ls", "rs", "[]", "[\"a\"]", "Text.sort(ys)", "co-[o:Orders]->", "co-[o:Orders]->.Tags"] {
        let found: Vec<String> = told(&format!("  s = Text.length({list})")).into_iter().map(|d| d.message).collect();
        let [message] = found.as_slice() else { panic!("{list}: {found:?}") };
        let remedy = message.split('`').nth(3).unwrap().to_string();
        assert_eq!(remedy, format!("count({list})"), "{message}");
        assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{message}");
        tried += 1;
    }
    for list in ["map(ys, (y) => y)", "filter(ys, (y) => true)"] {
        let found: Vec<String> = told(&format!("  s = Text.length({list})")).into_iter().map(|d| d.message).collect();
        assert_eq!(found, ["`Text.length` takes text; a list is counted with `count`; the old call answered 0 for a list field that holds an empty text, where `count` answers 1, so `listen-fire upgrade --all` applies it"], "{list}");
    }
    // Whether a list holds anything, written with the retired `EXISTS`, is
    // its count above 0, over the argument as written; no call where it
    // cannot be quoted, and the fix renames the callee and compares.
    for list in ["ys", "xs", "ls", "rs"] {
        for (body, remedy) in [(format!("  s = EXISTS({list})"), format!("count({list}) > 0")), (format!("  s = EXISTS({list}) && true"), format!("(count({list}) > 0) && true"))] {
            let d = refused(&body);
            assert_eq!(d.message, format!("the retired spelling `EXISTS` of a list is written `count({list}) > 0`"), "{body}");
            assert_eq!(applied(&body, &d), format!("  s = {remedy}"), "{body}");
            assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{body}");
            tried += 1;
        }
    }
    for list in ["map(ys, (y) => y)", "filter(ys, (y) => true)"] {
        for (body, remedy) in [(format!("  s = EXISTS({list})"), format!("count({list}) > 0")), (format!("  s = EXISTS({list}) && true"), format!("(count({list}) > 0) && true"))] {
            let d = refused(&body);
            assert_eq!(d.message, "the retired spelling `EXISTS` of a list is written as its count above 0, with `count`", "{body}");
            assert_eq!(applied(&body, &d), format!("  s = {remedy}"), "{body}");
            assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{body}");
        }
    }
    let found: Vec<String> = told("  s = co-[o:Orders WHERE Text.length(o.Tags) > 1]->").into_iter().map(|d| d.message).collect();
    assert_eq!(found, ["`Text.length` takes text; a list's length is `count(o.Tags)`; the old call answered 0 for a list field that holds an empty text, where `count` answers 1, so `listen-fire upgrade --all` applies it"]);
    assert!(clean("  s = co-[o:Orders WHERE count(o.Tags) > 1]->"), "the remedy inside brackets checks clean");
    tried += 1;
    // Each of the eight new folds over `ys`, `["a"]` and `j.items`; the
    // retired sum and average over the same three; the retired minimum and
    // maximum over `j.items`, one remedy per type of member (three each,
    // listed once per successor they rename to), and over `ys`, `["a"]` and
    // a walk read of text, sorted (listed once per successor too); a walk
    // read of text converted for each fold (ten, now that it is the list it
    // is); the four
    // sorts over `j.items` (a sort of text members names `Text.sort`, which
    // takes them, rather than converting them); and the round's.
    assert_eq!(tried, 51 + 2 * 3 * 3 + 4 + 10 + 8 + 10, "every remedy of text and of unknown members, of a round with places, of a list's length and of whether it holds anything");
}

#[test]
fn a_retired_fold_inside_walk_brackets_is_judged_as_outside() {
    let walk = |call: &str| format!("  s = co-[o:Orders WHERE {call} > 3]->");
    for (old, new) in FOLDS {
        let d = refused(&walk(&format!("{old}(o.Scores)")));
        assert_eq!(d.message, format!("the retired spelling `{old}` of a list of numbers is written `{new}`{}", fold_change(old)));
        assert!(!is_safe(&d), "{old}");
        let fixed = applied(&walk(&format!("{old}(o.Scores)")), &d);
        assert_eq!(fixed, walk(&format!("{new}(o.Scores)")));
        // The new name is evaluable there: no refusal but what its answer
        // may be absent asks.
        assert!(told(&fixed).iter().all(|d| d.code == "MOV_ABSENT_REQUIRED"), "{fixed}: {:?}", told(&fixed));
        // Text members: what is true, and no remedy (no closure is written
        // inside the brackets).
        let text = refused(&walk(&format!("{old}(o.Tags)")));
        assert!(text.fix.is_none());
        assert!(text.message.ends_with("list of numbers, and this list's members are text") || text.message.ends_with("list of date and times, and this list's members are text"), "{}", text.message);
        // What the rewrite cannot judge: only that the name is retired and
        // what replaces it.
        let retirement = movement_parser::surface::table::retirement(&old.strip_prefix("List.").unwrap().to_ascii_uppercase()).unwrap();
        let default = format!("the retired spelling `{old}` is {}", retirement.replaced_by());
        assert_eq!(refused(&walk(&format!("{old}(o.Amount)"))).message, default);
        assert_eq!(refused(&format!("  s = {old}(xs, xs)")).message, default);
        assert_eq!(refused(&format!("  s = {old}(t)")).message, default);
        assert!(refused(&format!("  s = {old}(t)")).fix.is_none());
    }
    // A union of lists is judged by its members.
    assert_eq!(
        refused("  u = t == \"a\" ? xs : ys\n  s = List.sum(u)").message,
        "the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers, and this list's members are number | text"
    );
}

#[test]
fn the_canonical_spellings_are_refused_inside_and_outside_brackets() {
    for (canonical, (_, new)) in ["SUM", "AVG", "MIN", "MAX"].into_iter().zip(FOLDS) {
        let outside = format!("  s = {canonical}(xs)");
        let d = refused(&outside);
        assert_eq!(applied(&outside, &d), format!("  s = {new}(xs)"));
        let inside = format!("  s = co-[o:Orders WHERE {canonical}(o.Scores) > 3]->");
        let d = refused(&inside);
        assert_eq!(d.message, format!("the retired spelling `{canonical}` of a list of numbers is written `{new}`{}", fold_change(canonical)));
        assert_eq!(applied(&inside, &d), format!("  s = co-[o:Orders WHERE {new}(o.Scores) > 3]->"));
        let lower = canonical.to_ascii_lowercase();
        assert!(refused(&format!("  s = co-[o:Orders WHERE {lower}(o.Scores) > 3]->")).fix.is_some(), "{lower}");
    }
}

/// Every fold's rename is asked, saying what changes: the old calls read an
/// absent member as 0 (`List.sum` added it as 0, which skipping it adds up
/// to) and answered otherwise for a member that is no number, which the
/// successors answer absent for. A list with neither (an ordinary one, an
/// empty one) is answered alike (the engine's
/// `the_number_folds_answer_what_the_old_folds_did_over_numbers`), but the
/// checker cannot see that no member is one.
#[test]
fn a_rename_that_changes_an_absent_member_or_a_member_that_is_no_number_is_asked() {
    for list in ["[1, null]", "co-[o:Orders]->.Opt", "xs"] {
        for (old, new) in FOLDS {
            let d = refused(&format!("  s = {old}({list})"));
            assert_eq!(d.message, format!("the retired spelling `{old}` of a list of numbers is written `{new}`{}", fold_change(old)), "{old}({list})");
            assert!(!is_safe(&d), "{old}({list})");
            assert_eq!(applied(&format!("  s = {old}({list})"), &d), format!("  s = {new}({list})"));
        }
    }
}

/// `e = []` is a list of nothing, as the literal is (TypeScript's
/// `never[]`): a function that takes a list of numbers takes it, by its
/// type and not by a case on the name, as it takes the literal.
#[test]
fn a_name_bound_to_an_empty_literal_is_a_list_of_nothing() {
    assert_eq!(errors("  s = Number.sum([])"), vec![]);
    assert_eq!(codes("  e = []\n  s = Number.sum(e)"), Vec::<&str>::new());
}

/// An old fold inside another's closure: the closure's parameter is typed
/// from the list it maps, so both get their rename, and one upgrade pass
/// makes both.
#[test]
fn nested_old_folds_each_get_their_rename() {
    let body = "  s = List.sum(map(rs, (r) => List.max(r.ys)))";
    let found: Vec<Diagnostic> = check(body).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|d| d.fix.is_some() && !is_safe(d)), "{found:?}");
    let outer = applied(body, &found[1]);
    let both = applied(&outer, &check(&outer).into_iter().find(|d| d.code == "MOV_V5_SPELLING").unwrap());
    assert_eq!(both, "  s = Number.sum(map(rs, (r) => Number.largest(r.ys)))");
}

// ── Earliest and latest ──

/// The retired fold, the date function that replaces it for dates, and the
/// date and time one.
const DATE_FOLDS: [(&str, &str, &str); 2] = [("List.min", "Date.earliest", "DateTime.earliest"), ("List.max", "Date.latest", "DateTime.latest")];

#[test]
fn date_extremes_take_dates() {
    // An absent member is skipped, so a parse that may answer absent is a
    // list of dates.
    let parsed = "  orders = co-[o:Orders]->\n  d = Date.earliest(map(orders, (o) => Date.parse(o.Note)))";
    assert_eq!(errors(parsed), vec![]);
    assert_eq!(type_of(parsed, "d"), "date | null");
    for (_, date, datetime) in DATE_FOLDS {
        for arg in ["ds", "co-[o:Orders]->.Close", "[]", "[null]"] {
            assert_eq!(errors(&format!("  d = {date}({arg})")), vec![], "{date}({arg})");
        }
        assert_eq!(type_of(&format!("  d = {date}(ds)"), "d"), "date | null");
        for arg in ["dts", "co-[o:Orders]->.At", "[]"] {
            assert_eq!(errors(&format!("  d = {datetime}({arg})")), vec![], "{datetime}({arg})");
        }
        assert_eq!(type_of(&format!("  d = {datetime}(dts)"), "d"), "datetime | null");
    }
    assert_eq!(errors("  d = Date.earliest([1])"), vec![("MOV_BUILTIN_ARG_TYPE", "Date.earliest takes a list of dates, and this list's members are numbers; `Number.smallest` takes such a list".into())]);
    // A date is not a date and time, nor the other way round.
    assert_eq!(errors("  d = DateTime.latest(ds)"), vec![("MOV_BUILTIN_ARG_TYPE", "DateTime.latest takes a list of date and times, and this list's members are dates; `Date.latest` takes such a list".into())]);
    assert_eq!(errors("  d = Date.latest(dts)"), vec![("MOV_BUILTIN_ARG_TYPE", "Date.latest takes a list of dates, and this list's members are date and times; `DateTime.latest` takes such a list".into())]);
    assert_eq!(
        errors("  d = Date.earliest(ys)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Date.earliest takes a list of dates, and this list's members are text: convert them first; a member that does not read as a date is skipped — `map(ys, (x) => Date.parse(x))`".into())]
    );
    assert_eq!(
        errors("  d = DateTime.latest(j.items)"),
        vec![(
            "MOV_BUILTIN_ARG_TYPE",
            "DateTime.latest takes a list of date and times, and the checker does not know what this list's members are: convert them first; a member that does not read as a date and time is skipped — `map(j.items, (x) => DateTime.parse(x))`".into()
        )]
    );
    assert_eq!(codes("  d = Date.earliest(t)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}

/// The old call over dates never answered a date (it read each member as a
/// number); the new one answers a date, so the rename is asked.
#[test]
fn a_date_min_is_respelled_only_with_all() {
    let body = "  orders = co-[o:Orders]->\n  due = List.min(map(orders, (o) => o.Close))";
    let d = refused(body);
    assert_eq!(d.message, "the retired spelling `List.min` of a list of dates is written `Date.earliest`; the old call never answered a date, so `listen-fire upgrade --all` applies it");
    assert!(d.fix.as_ref().unwrap().get("safe").is_none_or(|s| s == false));
    let fixed = applied(body, &d);
    assert_eq!(fixed, "  orders = co-[o:Orders]->\n  due = Date.earliest(map(orders, (o) => o.Close))");
    assert_eq!(errors(&fixed), vec![]);
    for (old, date, datetime) in DATE_FOLDS {
        for (list, of, now) in [("ds", "dates", date), ("co-[o:Orders]->.Close", "dates", date), ("dts", "date and times", datetime), ("co-[o:Orders]->.At", "date and times", datetime)] {
            let body = format!("  d = {old}({list})");
            let d = refused(&body);
            assert_eq!(d.message, format!("the retired spelling `{old}` of a list of {of} is written `{now}`; the old call never answered a date, so `listen-fire upgrade --all` applies it"));
            assert!(d.fix.as_ref().unwrap().get("safe").is_none_or(|s| s == false), "{body}");
            assert_eq!(applied(&body, &d), format!("  d = {now}({list})"));
        }
        // Whether a member may be absent changes nothing: the old call
        // never answered a date whatever the members.
        let maybe = format!("  orders = co-[o:Orders]->\n  d = {old}(map(orders, (o) => Date.parse(o.Note)))");
        assert!(refused(&maybe).fix.as_ref().unwrap().get("safe").is_none_or(|s| s == false));
        // Inside walk brackets, as outside.
        let walk = refused(&format!("  s = co-[o:Orders WHERE {old}(o.Dates) != null]->"));
        assert_eq!(walk.fix.as_ref().unwrap()["edits"][0]["text"], date);
    }
}

#[test]
fn round_takes_one_number() {
    assert_eq!(errors("  s = Number.round(2.5)"), vec![]);
    assert_eq!(errors("  s = Number.round(n)"), vec![]);
    assert_eq!(errors("  s = Number.toPrecision(n, 2)"), vec![]);
    assert_eq!(type_of("  s = Number.toPrecision(n, 2)", "s"), "number");
    assert_eq!(codes("  s = Number.toPrecision(t, 2)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  s = Number.toPrecision(n, t)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  s = Number.toPrecision(n)"), vec!["MOV_EXPR_PARSE"]);
}

#[test]
fn a_round_with_places_is_refused_with_the_call_that_keeps_them() {
    let unsafe_fix = |d: &Diagnostic| d.fix.as_ref().unwrap().get("safe").is_none_or(|s| s == false);
    let sentence = |x: &str, places: &str| {
        format!("Number.round takes one number and answers a whole number, and the places it was given were never used: to keep {places} decimal places write `Number.toPrecision({x}, {places})`")
    };
    let body = "  s = Number.round(n, 2)";
    let d = refused(body);
    assert_eq!(d.message, sentence("n", "2"));
    assert!(unsafe_fix(&d));
    assert_eq!(applied(body, &d), "  s = Number.toPrecision(n, 2)");
    assert_eq!(errors(body).iter().map(|(code, _)| *code).collect::<Vec<_>>(), vec!["MOV_V5_SPELLING"], "no second error for the second argument");
    // Inside walk brackets, as outside.
    let walk = "  s = co-[o:Orders WHERE Number.round(o.Amount, 1) > 3]->";
    let d = refused(walk);
    assert_eq!(d.message, sentence("o.Amount", "1"));
    assert!(unsafe_fix(&d));
    assert_eq!(applied(walk, &d), "  s = co-[o:Orders WHERE Number.toPrecision(o.Amount, 1) > 3]->");
    // The walk word the older language wrote, and the older call.
    for call in ["ROUND(o.Amount, 1)", "round(o.Amount, 1)"] {
        let walk = format!("  s = co-[o:Orders WHERE {call} > 3]->");
        let d = refused(&walk);
        assert_eq!(d.message, sentence("o.Amount", "1"), "{call}");
        assert_eq!(applied(&walk, &d), "  s = co-[o:Orders WHERE Number.toPrecision(o.Amount, 1) > 3]->");
    }
    let d = refused("  s = ROUND(n, 2)");
    assert_eq!(d.message, sentence("n", "2"));
    assert_eq!(applied("  s = ROUND(n, 2)", &d), "  s = Number.toPrecision(n, 2)");
    // One argument keeps no finding where it is written well.
    assert_eq!(errors("  s = co-[o:Orders WHERE Number.round(o.Amount) > 3]->"), vec![]);
}

/// Places that are not a number that is never absent: the call is refused,
/// once, naming `Number.toPrecision`, with no call printed and no fix, as a
/// `Number.toPrecision` of them would itself be refused.
#[test]
fn a_round_with_places_that_are_no_number_prints_no_call() {
    let sentence = "Number.round takes one number and answers a whole number, and the places it was given were never used: Number.toPrecision keeps decimal places, and takes the number of places as a number that is never absent";
    for body in [
        "  s = Number.round(n, \"2\")",
        "  s = Number.round(n, Number.average(xs))",
        "  s = ROUND(n, t)",
        "  s = co-[o:Orders WHERE Number.round(o.Amount, o.Opt) > 3]->",
        "  s = co-[o:Orders WHERE ROUND(o.Amount, o.Note) > 3]->",
    ] {
        let d = refused(body);
        assert_eq!(d.message, sentence, "{body}");
        assert!(d.fix.is_none(), "{body}: {d:?}");
        assert_eq!(codes(body), vec!["MOV_V5_SPELLING"], "{body}: refused once");
    }
    // A field of the hop's record that is a number is typed as one.
    let walk = "  s = co-[o:Orders WHERE Number.round(o.Amount, o.Amount) > 3]->";
    assert_eq!(applied(walk, &refused(walk)), "  s = co-[o:Orders WHERE Number.toPrecision(o.Amount, o.Amount) > 3]->");
}

/// The second argument stays in the tree and is checked as any expression:
/// its own errors and rewrites are reported beside the round's refusal.
#[test]
fn a_round_checks_its_second_argument() {
    let told = errors("  s = Number.round(n, nowhere)");
    assert!(told.iter().any(|(code, message)| *code == "MOV_V5_SPELLING" && message.starts_with("Number.round takes one number")), "{told:?}");
    assert!(told.iter().any(|(code, message)| *code != "MOV_V5_SPELLING" && message.contains("nowhere")), "{told:?}");
    let inside = errors("  s = co-[o:Orders WHERE Number.round(o.Amount, nowhere) > 3]->");
    assert!(inside.iter().any(|(code, message)| *code != "MOV_V5_SPELLING" && message.contains("nowhere")), "{inside:?}");
    // A retired fold in the places keeps its typed rewrite.
    let body = "  s = Number.round(n, List.sum(xs))";
    let found: Vec<Diagnostic> = check(body).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    let sum = found.iter().find(|d| d.message.starts_with("the retired spelling `List.sum`")).unwrap_or_else(|| panic!("{found:?}"));
    assert_eq!(sum.fix.as_ref().unwrap()["edits"][0]["text"], "Number.sum");
    assert!(found.iter().any(|d| d.message.starts_with("Number.round takes one number")), "{found:?}");
    assert_eq!(found.len(), 2, "{found:?}");
}

/// No argument, or three: the ordinary count of arguments, nothing of
/// `Number.toPrecision`.
#[test]
fn a_round_of_another_count_is_the_ordinary_arity_error() {
    for body in ["  s = Number.round()", "  s = Number.round(n, 1, 2)"] {
        let told = errors(body);
        assert_eq!(told.iter().map(|(code, _)| *code).collect::<Vec<_>>(), vec!["MOV_BUILTIN_ARGS"], "{body}: {told:?}");
        assert!(told[0].1.starts_with("'Number.round' takes 1 argument, got "), "{told:?}");
        assert!(!told[0].1.contains("toPrecision"), "{told:?}");
    }
}

/// A list of the other date type is refused with the function of the family
/// that takes it, and that call on the same argument checks clean.
#[test]
fn a_list_of_the_other_date_type_names_the_sibling_that_takes_it() {
    for (call, list, sibling) in [("Date.earliest", "dts", "DateTime.earliest"), ("Date.latest", "dts", "DateTime.latest"), ("DateTime.earliest", "ds", "Date.earliest"), ("DateTime.latest", "ds", "Date.latest")] {
        let message = errors(&format!("  d = {call}({list})")).remove(0).1;
        assert!(message.ends_with(&format!("; `{sibling}` takes such a list")), "{message}");
        assert_eq!(errors(&format!("  d = {sibling}({list})")), vec![], "{sibling}({list})");
    }
    // The number folds name the date function for dates, and nothing for
    // text, which no function of their family takes.
    assert!(errors("  d = Number.smallest(dts)")[0].1.ends_with("; `DateTime.earliest` takes such a list"));
    assert!(errors("  d = Date.earliest(bs)")[0].1.ends_with("this list's members are booleans"));
    assert!(errors("  d = Number.sum(ds)")[0].1.ends_with("this list's members are dates"));
}

/// A fold whose members are unknown (JSON) has a successor for each type of
/// member the checker could know, so each is offered, over the argument as
/// written; no fix is attached. A fold with one successor offers its one.
#[test]
fn a_retired_fold_over_unknown_members_offers_each_successor() {
    let d = refused("  m = List.min(j.items)");
    assert!(d.fix.is_none());
    assert_eq!(
        d.message,
        "the retired spelling `List.min` is replaced by `Number.smallest` for a list of numbers, `Date.earliest` for a list of dates or `DateTime.earliest` for a list of date and times, and the checker does not know what this list's members are: convert them first; a member that does not read as one of them is skipped — for numbers `Number.smallest(map(j.items, (x) => Number.parse(x)))`, for dates `Date.earliest(map(j.items, (x) => Date.parse(x)))` or for date and times `DateTime.earliest(map(j.items, (x) => DateTime.parse(x)))`"
    );
    let d = refused("  m = List.max(j.items)");
    assert!(d.fix.is_none());
    assert!(d.message.contains("for dates `Date.latest(map(j.items, (x) => Date.parse(x)))`"), "{}", d.message);
    // A list of text is no successor's: it is sorted, a walk read too (no
    // `map` is written), its argument written out.
    let walked = refused("  m = List.min(co-[o:Orders]->.Note)");
    assert!(walked.message.ends_with("this list's members are text: sort them and take the first — `first(Text.sort(co-[o:Orders]->.Note))`"), "{}", walked.message);
    assert!(refused("  m = List.min(ys)").message.ends_with("this list's members are text: sort them and take the first — `first(Text.sort(ys))`"));
    // Inside walk brackets no closure is written, so no remedy.
    assert!(!refused("  s = co-[o:Orders WHERE List.min(o.Tags) != null]->").message.contains("convert them first"));
}

/// A retired date fold inside another's closure: the inner call over a
/// record's dates and the outer over what the inner answers (dates, or absent)
/// are each the unasked rename of their own (`Date.earliest`, then
/// `Date.latest`); one upgrade pass with `--all` makes both.
#[test]
fn a_retired_date_fold_inside_another_gets_its_own_fix() {
    let body = "  orders = co-[o:Orders]->\n  s = List.max(map(orders, (o) => List.min(o.Dates)))";
    let found: Vec<Diagnostic> = check(body).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 2, "{found:?}");
    let renamed_to = |d: &Diagnostic| d.fix.as_ref().unwrap()["edits"][0]["text"].as_str().unwrap().to_string();
    assert_eq!(found.iter().map(renamed_to).collect::<Vec<_>>(), ["Date.earliest", "Date.latest"], "inner then outer: {found:?}");
    assert!(found.iter().all(|d| d.fix.as_ref().is_some_and(|f| f.get("safe").is_none_or(|s| s == false))), "{found:?}");
    let outer = applied(body, &found[1]);
    let both = applied(&outer, &check(&outer).into_iter().find(|d| d.code == "MOV_V5_SPELLING").unwrap());
    assert_eq!(both, "  orders = co-[o:Orders]->\n  s = Date.latest(map(orders, (o) => Date.earliest(o.Dates)))");
    assert_eq!(errors(&both), vec![]);
}

#[test]
fn date_and_time_extremes_take_members_that_may_be_absent() {
    for fold in ["Date.earliest", "Date.latest"] {
        assert_eq!(errors(&format!("  orders = co-[o:Orders]->\n  d = {fold}(map(orders, (o) => Date.parse(o.Note)))")), vec![], "{fold}");
    }
    for fold in ["DateTime.earliest", "DateTime.latest"] {
        assert_eq!(errors(&format!("  orders = co-[o:Orders]->\n  d = {fold}(map(orders, (o) => DateTime.parse(o.Note)))")), vec![], "{fold}");
        assert_eq!(type_of(&format!("  orders = co-[o:Orders]->\n  d = {fold}(map(orders, (o) => DateTime.parse(o.Note)))"), "d"), "datetime | null");
    }
}

/// Members that are, or may be, JSON values are no list a conversion helps:
/// `Number.parse` refuses a JSON value, so no call is printed and the message
/// says what to do instead. A field read off a JSON value (`j.items`) has no
/// type at all (the checker cannot say what it is), so its members are
/// unknown rather than JSON, and `Number.parse` takes an untyped member.
#[test]
fn json_members_print_no_conversion() {
    let json = "this list's members are JSON values: each is a structured value and nothing describes its shape, and no function reads inside a JSON value";
    for list in ["jl", "j", "[j]", "[1, j]"] {
        assert_eq!(errors(&format!("  s = Number.sum({list})")), vec![("MOV_BUILTIN_ARG_TYPE", format!("Number.sum takes a list of numbers, and {json}"))], "{list}");
    }
    assert_eq!(
        refused("  s = List.min(jl)").message,
        format!("the retired spelling `List.min` is replaced by `Number.smallest` for a list of numbers, `Date.earliest` for a list of dates or `DateTime.earliest` for a list of date and times, and {json}")
    );
    assert!(refused("  s = List.min(jl)").fix.is_none());
    // Number.parse still refuses a JSON value.
    assert_eq!(codes("  s = Number.parse(j)"), vec!["MOV_JSON_OPAQUE"]);
    assert_eq!(codes("  s = Date.parse(j)"), vec!["MOV_JSON_OPAQUE"]);
    // `j.items` is untyped, so its remedy is written and checks clean.
    assert_eq!(codes("  s = Number.sum(j.items)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(errors("  s = Number.sum(map(j.items, (x) => Number.parse(x)))"), vec![]);
}

/// A remedy quotes the argument as the author wrote it, never a stand-in.
#[test]
fn a_remedy_quotes_the_argument_as_written() {
    assert_eq!(
        errors("  s = Number.sum(map(ys, (y) => y))")[0].1,
        format!("Number.sum takes a list of numbers, and this list's members are text: {CONVERT} — `map(map(ys, (y) => y), (x) => Number.parse(x))`")
    );
    assert_eq!(
        refused("  s = List.sum([\"a\"])").message,
        format!("the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers, and this list's members are text: {CONVERT} — `Number.sum(map([\"a\"], (x) => Number.parse(x)))`")
    );
}


const SORTS: [&str; 4] = ["Number.sort", "Text.sort", "Date.sort", "DateTime.sort"];

/// `Number.sort`, `Text.sort`, `Date.sort` and `DateTime.sort` take a list
/// of their type, or rank any list by what a function answers for each
/// member, which is held to their type as the members are; each answers an
/// ordered list of the members.
#[test]
fn typed_sorts_check_their_type() {
    for (body, ty) in [
        ("  s = Number.sort([3, 1])", "number[]"),
        ("  s = Text.sort(ys, { order: \"desc\" })", "text[]"),
        ("  s = Date.sort(ds, { order: \"asc\" })", "date[]"),
        ("  s = DateTime.sort(dts)", "datetime[]"),
        ("  s = Number.sort(co-[o:Orders]->.Amount)", "number[]"),
        ("  s = Date.sort(rows, (d) => d.Close)", "{ score: number, Name: text, Close: date, At: datetime, Done: boolean }[]"),
        ("  s = Number.sort(rows, (r) => r.score, { order: \"desc\" })", "{ score: number, Name: text, Close: date, At: datetime, Done: boolean }[]"),
        ("  s = DateTime.sort(rows, (r) => r.At)", "{ score: number, Name: text, Close: date, At: datetime, Done: boolean }[]"),
        ("  s = Text.sort(rows, (r) => r.Name)", "{ score: number, Name: text, Close: date, At: datetime, Done: boolean }[]"),
    ] {
        assert_eq!(errors(body), vec![], "{body}");
        assert_eq!(type_of(body, "s"), ty, "{body}");
    }
    // A member, or a key, that may be absent goes last: accepted.
    for body in ["  s = Number.sort([1, null])", "  s = Number.sort(co-[o:Orders]->.Opt)", "  s = Number.sort(rows, (r) => Number.parse(r.Name))", "  s = Date.sort(rows, (r) => Date.parse(r.Name))"] {
        assert_eq!(errors(body), vec![], "{body}");
    }
    // The answer is ordered: a fold that needs an order takes it.
    let by = "  by = List.groupBy(rows, (r) => r.Name)\n";
    assert_eq!(errors(&format!("{by}  s = Text.join(Text.sort(Dict.keys(by)), \", \")")), vec![]);
    assert_eq!(errors(&format!("{by}  s = first(Text.sort(Dict.keys(by), {{ order: \"desc\" }})) ?? \"none\"")), vec![]);
    assert_eq!(errors(&format!("{by}  s = first(Text.sort(Dict.keys(by), (k) => k)) ?? \"none\"")), vec![]);
    assert_eq!(errors(&format!("{by}  s = first(Number.sort(Dict.values(by), (g) => count(g))) ?? []")), vec![]);
    assert!(codes(&format!("{by}  s = first(Dict.keys(by)) ?? \"none\"")).contains(&"MOV_FOLD_NEEDS_ORDER"));
    // A key that answers another type: the whole call by the sort of that
    // type, and for text the call with the key converted.
    assert_eq!(
        errors("  s = Number.sort(rows, (r) => r.Name)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort ranks the members by what its function answers, and it answers text — write `Text.sort(rows, (r) => r.Name)`, or convert the key: `Number.sort(rows, (r) => Number.parse(r.Name))`, where a member whose key does not read as a number goes last".into())]
    );
    assert_eq!(
        errors("  s = Text.sort(rows, (r) => r.score, { order: \"desc\" })"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Text.sort ranks the members by what its function answers, and it answers a number — write `Number.sort(rows, (r) => r.score, { order: \"desc\" })`".into())]
    );
    assert_eq!(
        errors("  s = first(Date.sort(rows, (r) => r.At)) ?? 0"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Date.sort ranks the members by what its function answers, and it answers a date and time — write `DateTime.sort(rows, (r) => r.At)`".into())]
    );
    assert_eq!(errors("  s = Number.sort(rows, (r) => r.Done)"), vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort ranks the members by what its function answers, and it answers a boolean".into())]);
    assert_eq!(
        errors("  s = Number.sort(rows, (r) => j)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort ranks the members by what its function answers, and it answers a JSON value: it is a structured value and nothing describes its shape, and no function reads inside a JSON value, so a sort cannot rank by it".into())]
    );
    // A body that only returns is its expression; any other body is not
    // rewritten: the sort that ranks what it answers is named.
    assert_eq!(
        errors("  s = Number.sort(rows, (r) => {\n    return r.Name\n  })"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort ranks the members by what its function answers, and it answers text — write `Text.sort(rows, (r) => r.Name)`, or convert the key: `Number.sort(rows, (r) => Number.parse(r.Name))`, where a member whose key does not read as a number goes last".into())]
    );
    assert_eq!(
        errors("  s = Number.sort(rows, (r) => {\n    name = r.Name\n    return name\n  })"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort ranks the members by what its function answers, and it answers text; `Text.sort` ranks by text".into())]
    );
    // Plain members of another type: the member rule, which names the sort
    // that takes them.
    assert_eq!(errors("  s = Text.sort([1])"), vec![("MOV_BUILTIN_ARG_TYPE", "Text.sort takes a list of text, and this list's members are numbers; `Number.sort` takes such a list".into())]);
    assert_eq!(errors("  s = Number.sort(dts)"), vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort takes a list of numbers, and this list's members are date and times; `DateTime.sort` takes such a list".into())]);
    // Text the family has a sort for is named, not converted.
    assert_eq!(errors("  s = Number.sort(ys)"), vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort takes a list of numbers, and this list's members are text; `Text.sort` takes such a list".into())]);
    assert_eq!(errors("  s = Number.sort(bs)"), vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort takes a list of numbers, and this list's members are booleans".into())]);
    // Unknown members are converted, written out as text for a text sort.
    assert_eq!(
        errors("  s = Text.sort(j.items)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Text.sort takes a list of text, and the checker does not know what this list's members are: convert them first; this writes text, numbers, booleans and dates as their text, and an absent member as empty text, which sorts first; it is not for records or lists — `map(j.items, (x) => \"${x}\")`".into())]
    );
    assert_eq!(errors("  s = Text.sort(map(j.items, (x) => \"${x}\"))"), vec![]);
    // A plain sort's members are themselves: a key read off one is refused
    // under the sort's own name.
    assert_eq!(
        errors("  s = Number.sort(xs, (x) => x.score)"),
        vec![("MOV_SORT_KEY_ON_SCALAR", "Number.sort reads this key off each member, and these members are plain values — there is nothing to read it from. Order them by themselves: `Number.sort(…)` or `Number.sort(…, { order: \"desc\" })`.".into())]
    );
}

/// The keyed sorts' remedies, put in the program, check clean.
#[test]
fn every_sort_key_remedy_checks_clean() {
    let mut tried = 0;
    for sort in SORTS {
        for key in ["r.score", "r.Name", "r.Close", "r.At", "Number.parse(r.Name)", "Date.parse(r.Name)"] {
            for settings in ["", ", { order: \"desc\" }"] {
                let body = format!("  s = {sort}(rows, (r) => {key}{settings})");
                for (_, message) in errors(&body) {
                    let remedies: Vec<String> = message.split('`').skip(1).step_by(2).map(str::to_string).collect();
                    assert!(!remedies.is_empty(), "{body}: {message}");
                    for remedy in remedies {
                        assert!(remedy.starts_with(&format!("{}(rows, (r) => ", remedy.split('(').next().unwrap())) && remedy.ends_with(&format!("{settings})")), "{body}: {message}");
                        assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{body}: {message}");
                        tried += 1;
                    }
                }
            }
        }
    }
    // Of 4 sorts × 6 keys, the 18 that do not fit, each with and without
    // settings; a text key's three conversions add one each.
    assert_eq!(tried, 2 * (18 + 3));
}


/// What a sort's settings are, as every settings mistake says it.
fn settings_rule(sort: &str) -> String {
    format!("`{sort}`'s settings are `{{ order: \"asc\" }}` or `{{ order: \"desc\" }}`, written in place")
}

/// A settings mistake draws one finding, at the settings record, saying
/// the rule: plain, keyed, and inside walk brackets (the retired `sort`'s:
/// `a_retired_sort_with_a_settings_mistake_is_refused_once`).
#[test]
fn a_sort_settings_mistake_is_one_finding_at_the_record() {
    let plain = [("Number.sort", "xs"), ("Text.sort", "ys"), ("Date.sort", "ds"), ("DateTime.sort", "dts")];
    let keys = ["(r) => r.score", "(r) => r.Name", "(r) => r.Close", "(r) => r.At"];
    let mistakes = ["{ order: n }", "{ order: \"DESC\" }", "{ limit: 3 }", "{ ordr: \"desc\" }", "{ order: \"desc\", limit: 3 }", "{ order: \"desc\", order: \"asc\" }", "{ ...j }"];
    for ((sort, list), key) in plain.into_iter().zip(keys) {
        for settings in mistakes {
            for call in [format!("{sort}({list}, {settings})"), format!("{sort}({list}, (x) => x, {settings})"), format!("{sort}(rows, {key}, {settings})")] {
                let body = format!("  s = {call}");
                let found = told(&body);
                assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.clone())).collect::<Vec<_>>(), vec![("MOV_COLLECTION_OP_CONFIG", settings_rule(sort))], "{body}");
                let col = body.find(settings).unwrap() + 1;
                assert_eq!((found[0].span.start.line, found[0].span.start.col, found[0].span.end.col), (4, col, col + settings.len()), "{body}");
            }
        }
    }
    let bracket = "  s = count(co-[o:Orders WHERE (first(Number.sort(o.Scores, { order: \"DESC\" })) ?? 0) > 3]->)";
    assert_eq!(errors(bracket), vec![("MOV_COLLECTION_OP_CONFIG", settings_rule("Number.sort"))], "{bracket}");
}

/// A row of `rows`, as a function's parameter declares it.
const ROW: &str = "{ score: number, Name: text, Close: date, At: datetime, Done: boolean }";

/// What converting a key to text says before the converted call.
const KEY_AS_TEXT: &str = "this writes text, numbers, booleans and dates as their text, and an absent key as empty text, which sorts first; it is not for records or lists";

/// The one MOV_BUILTIN_ARG_TYPE `body` raises, and each remedy it prints
/// put in place of the call, checked clean.
fn refused_with_clean_remedies(body: &str, message: &str) {
    assert_eq!(errors(body), vec![("MOV_BUILTIN_ARG_TYPE", message.to_string())], "{body}");
    let remedies: Vec<&str> = message.split('`').skip(1).step_by(2).collect();
    assert!(!remedies.is_empty(), "{message}");
    let (bound, _) = body.rsplit_once("  s = ").unwrap();
    for remedy in remedies {
        let fixed = format!("{bound}  s = {remedy}");
        assert_eq!(errors(&fixed), vec![], "{fixed}");
    }
}

/// A typed sort refuses a key the checker cannot type, with the key
/// converted, and a key that never answers a value; a key whose own
/// expression is refused draws that error alone.
#[test]
fn a_typed_sort_refuses_a_key_it_cannot_rank_by() {
    let goes_last = |one: &str| format!("a member whose key does not read as {one} goes last");
    let cases = [
        ("Number.sort", goes_last("a number"), "(r) => Number.parse(j.x)"),
        ("Text.sort", KEY_AS_TEXT.to_string(), "(r) => \"${j.x}\""),
        ("Date.sort", goes_last("a date"), "(r) => Date.parse(j.x)"),
        ("DateTime.sort", goes_last("a date and time"), "(r) => DateTime.parse(j.x)"),
    ];
    for (sort, said, key) in &cases {
        for settings in ["", ", { order: \"desc\" }"] {
            let body = format!("  s = {sort}(rows, (r) => j.x{settings})");
            let message = format!("{sort} ranks the members by what its function answers, and the checker does not know what it answers: convert the key first; {said} — `{sort}(rows, {key}{settings})`");
            refused_with_clean_remedies(&body, &message);
        }
    }
    // A member that is a JSON value: what is read off it is untyped too.
    refused_with_clean_remedies(
        "  s = Number.sort(jl, (r) => r.x)",
        "Number.sort ranks the members by what its function answers, and the checker does not know what it answers: convert the key first; a member whose key does not read as a number goes last — `Number.sort(jl, (r) => Number.parse(r.x))`",
    );
    // A named key is called in the converted one.
    refused_with_clean_remedies(
        &format!("  k = (r: <{ROW}>) => j.x\n  s = Number.sort(rows, k)"),
        "Number.sort ranks the members by what its function answers, and the checker does not know what it answers: convert the key first; a member whose key does not read as a number goes last — `Number.sort(rows, (r) => Number.parse(k(r)))`",
    );
    refused_with_clean_remedies(
        &format!("  r = (row: <{ROW}>) => j.x\n  s = Text.sort(rows, r)"),
        &format!("Text.sort ranks the members by what its function answers, and the checker does not know what it answers: convert the key first; {KEY_AS_TEXT} — `Text.sort(rows, (x) => \"${{r(x)}}\")`"),
    );
    // A key that is never there has nothing to rank by.
    for key in ["(r) => null", "(r) => fail(\"no key\")"] {
        assert_eq!(
            errors(&format!("  s = Number.sort(rows, {key})")),
            vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort ranks the members by what its function answers, and it never answers a value, so there is nothing to rank the members by".into())],
            "{key}"
        );
    }
    // A key that may be absent goes last.
    for key in ["(r) => r.score ?? null", "(r) => Number.parse(r.Name)", "(r) => Number.parse(j.x)"] {
        assert_eq!(errors(&format!("  s = Number.sort(rows, {key})")), vec![], "{key}");
    }
    // The key's own refusal is the one error.
    assert_eq!(codes("  s = Number.sort(rows, (r) => r.nope)"), vec!["MOV_DICT_UNKNOWN_KEY"]);
    assert_eq!(codes("  s = Text.sort(rows, (r) => nope)"), vec!["MOV_NAME_UNRESOLVED"]);
    assert_eq!(codes("  s = Date.sort(rows, nope)"), vec!["MOV_NAME_UNRESOLVED"]);
}

/// A named key's remedies are the calls by name, and its text converted
/// by calling it; each checks clean.
#[test]
fn a_named_key_remedy_checks_clean() {
    refused_with_clean_remedies(
        &format!("  score = (r: <{ROW}>) => r.score\n  s = Text.sort(rows, score)"),
        "Text.sort ranks the members by what its function answers, and it answers a number — write `Number.sort(rows, score)`",
    );
    refused_with_clean_remedies(
        &format!("  name = (r: <{ROW}>) => r.Name\n  s = Number.sort(rows, name, {{ order: \"desc\" }})"),
        "Number.sort ranks the members by what its function answers, and it answers text — write `Text.sort(rows, name, { order: \"desc\" })`, or convert the key: `Number.sort(rows, (r) => Number.parse(name(r)), { order: \"desc\" })`, where a member whose key does not read as a number goes last",
    );
}


/// A sort inside a walk's brackets: the retired `sort` gets the typed
/// judgement it gets outside them, its fix checking clean (a typed sort with
/// settings reads there as outside); a typed sort by a named key is refused
/// under its own name, with no call that cannot be written there; a closure
/// key is refused as any closure there.
#[test]
fn a_sort_inside_walk_brackets() {
    let in_brackets = |call: &str| format!("  key = (v: <number>) => v * 2\n  s = count(co-[o:Orders WHERE (first({call}) ?? 0) > 3]->)");
    let told_in_brackets = |call: &str| told(&in_brackets(call)).into_iter().map(|d| (leak(d.code), d.message, (d.span.start.col, d.span.end.col))).collect::<Vec<_>>();
    for (call, renamed) in [("sort(o.Scores)", "Number.sort(o.Scores)"), ("sort(o.Scores, { order: \"desc\" })", "Number.sort(o.Scores, { order: \"desc\" })")] {
        let d = refused(&in_brackets(call));
        assert_eq!(d.message, format!("the retired spelling `sort` of a list of numbers is written `Number.sort`{NAN_SORTED}"), "{call}");
        assert_eq!(d.fix.as_ref().unwrap().get("safe"), None, "{call}");
        let fixed = applied(&in_brackets(call), &d);
        assert_eq!(fixed, in_brackets(renamed));
        assert_eq!(errors(&fixed), vec![], "{fixed}");
        assert_eq!(told(&in_brackets(call)).len(), 1, "{call}");
    }
    // A list of text in brackets: `Text.sort`.
    let text = in_brackets("sort(o.Tags)").replace("?? 0) > 3", "?? \"\") == \"a\"");
    let d = refused(&text);
    assert_eq!(d.message, "the retired spelling `sort` of a list of text is written `Text.sort`");
    assert_eq!(errors(&applied(&text, &d)), vec![]);
    // A list the checker does not type there: what replaces it, no fix.
    let d = refused(&in_brackets("sort([o.Amount, 1])"));
    assert!(d.fix.is_none() && d.message.ends_with("and the checker does not know what this list's members are"), "{}", d.message);
    assert_eq!(
        told_in_brackets("Number.sort(o.Scores, key)"),
        vec![("MOV_CALL_NESTED", "'Number.sort' by a function runs once where it is written, and a walk's WHERE, ORDER BY and settings are read once per landing: here a sort ranks the members by themselves, with no function".to_string(), (39, 80))]
    );
    assert_eq!(
        told_in_brackets("Number.sort(o.Scores, (v) => v * 2)"),
        vec![("MOV_EXPR_CLOSURE_POSITION", "a closure cannot be written here — bind it to a name first and pass the name".to_string(), (7, 89))]
    );
    // The retired sort by a closure: refused as retired, and the closure as
    // any closure there; neither offers `sort`.
    let closure = told_in_brackets("sort(o.Scores, (v) => v * 2)");
    assert_eq!(closure.iter().map(|d| d.0).collect::<Vec<_>>(), ["MOV_V5_SPELLING", "MOV_EXPR_CLOSURE_POSITION"], "{closure:?}");
    assert_eq!(closure[0].1, "the retired spelling `sort` is replaced by `Number.sort` for a list of numbers, `Text.sort` for a list of text, `Date.sort` for a list of dates or `DateTime.sort` for a list of date and times");
    // By a named key: refused as retired alone.
    assert_eq!(told_in_brackets("sort(o.Scores, key)").iter().map(|d| d.0).collect::<Vec<_>>(), ["MOV_V5_SPELLING"]);
}

// ── `sort` retired (Task 5.5) ──

/// What the retired `sort` of members of each type gets, as `upgrade`
/// sees it: the fix's text, whether it is safe, and the message.
fn respelled(body: &str) -> (Option<String>, bool, String) {
    let d = refused(body);
    let fixed = d.fix.as_ref().map(|_| applied(body, &d));
    let safe = d.fix.as_ref().is_some_and(|f| f["safe"] == true);
    (fixed, safe, d.message)
}

/// `sort(xs)` and `sort(xs, { order })` are the sort of their members'
/// type: numbers, text (an option too), dates and an empty list unasked,
/// date and times only when asked; members the checker cannot type, or
/// JSON, are left for the author with what replaces it.
#[test]
fn plain_sorts_are_respelled_by_their_members() {
    let said = |of: &str, now: &str| format!("the retired spelling `sort` of a list of {of} is written `{now}`");
    for (list, of, now) in [
        ("xs", "numbers", "Number.sort"),
        ("[3, -1, null]", "numbers", "Number.sort"),
        ("co-[o:Orders]->.Amount", "numbers", "Number.sort"),
        ("ys", "text", "Text.sort"),
        ("co-[o:Orders]->.Status", "text", "Text.sort"),
        ("ds", "dates", "Date.sort"),
        ("[]", "numbers", "Number.sort"),
    ] {
        for settings in ["", ", { order: \"desc\" }"] {
            let body = format!("  s = sort({list}{settings})");
            let (fixed, safe, message) = respelled(&body);
            let differs = match now {
                "Number.sort" => NAN_SORTED,
                "Date.sort" => EMPTY_DATE_SORTED,
                _ => "",
            };
            assert_eq!(message, format!("{}{differs}", said(of, now)), "{body}");
            assert_eq!(safe, differs.is_empty(), "{body}");
            let fixed = fixed.unwrap();
            assert_eq!(fixed, format!("  s = {now}({list}{settings})"));
            assert_eq!(errors(&fixed), vec![], "{fixed}");
            assert_eq!(told(&body).len(), 1, "{body}");
        }
    }
    let (fixed, safe, message) = respelled("  s = sort(dts, { order: \"desc\" })");
    assert_eq!(
        message,
        "the retired spelling `sort` of a list of date and times is written `DateTime.sort`; the old call compared them as text, which can order them differently, so `listen-fire upgrade --all` applies it"
    );
    assert!(!safe);
    assert_eq!(fixed.as_deref(), Some("  s = DateTime.sort(dts, { order: \"desc\" })"));
    let replaced = "the retired spelling `sort` is replaced by `Number.sort` for a list of numbers, `Text.sort` for a list of text, `Date.sort` for a list of dates or `DateTime.sort` for a list of date and times";
    // Members the checker cannot type: one remedy per successor, no fix.
    let (fixed, _, message) = respelled("  s = sort(j.items)");
    assert_eq!(fixed, None);
    assert_eq!(
        message,
        format!("{replaced}, and the checker does not know what this list's members are: convert them first; a member that does not read as one of them goes last — for numbers `Number.sort(map(j.items, (x) => Number.parse(x)))`, for text `Text.sort(map(j.items, (x) => \"${{x}}\"))`, for dates `Date.sort(map(j.items, (x) => Date.parse(x)))` or for date and times `DateTime.sort(map(j.items, (x) => DateTime.parse(x)))`")
    );
    for remedy in remedies_of(&message) {
        assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{remedy}");
    }
    // JSON members are given a type, not converted.
    let (fixed, _, message) = respelled("  s = sort(jl)");
    assert_eq!(fixed, None);
    assert_eq!(message, format!("{replaced}, and this list's members are JSON values: each is a structured value and nothing describes its shape, and no function reads inside a JSON value"));
    // Members no sort ranks by themselves.
    let (fixed, _, message) = respelled("  s = sort(bs)");
    assert_eq!((fixed, message), (None, format!("{replaced}, and this list's members are booleans")));
    assert_eq!(respelled("  s = sort(rows)").0, None);
    // A typed sort of members that are not its type says so (Task 5.4's
    // member rule), and no sort of a member that does not read is said to
    // skip it: it goes last.
    assert!(errors("  s = Number.sort(j.items)")[0].1.contains("a member that does not read as a number goes last"));
}

/// `sort(xs, f)` is the sort of what `f` answers, renamed in place: in a
/// statement, with settings, and inside another function's closure.
#[test]
fn a_keyed_sort_is_respelled_by_what_its_function_answers() {
    for (key, now) in [("(r) => r.score", "Number.sort"), ("(r) => r.Name", "Text.sort"), ("(r) => r.Close", "Date.sort"), ("(r) => Number.parse(r.Name)", "Number.sort")] {
        for settings in ["", ", { order: \"desc\" }"] {
            let body = format!("  ranked = sort(rows, {key}{settings})");
            let (fixed, safe, message) = respelled(&body);
            let answers = match now {
                "Number.sort" => "numbers",
                "Text.sort" => "text",
                _ => "dates",
            };
            let differs = match now {
                "Number.sort" => NAN_SORTED,
                "Date.sort" => EMPTY_DATE_SORTED,
                _ => "",
            };
            assert_eq!(message, format!("the retired spelling `sort` by a function that answers {answers} is written `{now}`{differs}"), "{body}");
            assert_eq!(safe, differs.is_empty(), "{body}");
            let fixed = fixed.unwrap();
            assert_eq!(fixed, format!("  ranked = {now}(rows, {key}{settings})"));
            assert_eq!(errors(&fixed), vec![], "{fixed}");
            assert_eq!(told(&body).len(), 1, "{body}: {:?}", told(&body));
        }
    }
    let (fixed, safe, message) = respelled("  ranked = sort(rows, (r) => r.At)");
    assert_eq!(
        message,
        "the retired spelling `sort` by a function that answers date and times is written `DateTime.sort`; the old call compared them as text, which can order them differently, so `listen-fire upgrade --all` applies it"
    );
    assert!(!safe);
    assert_eq!(fixed.as_deref(), Some("  ranked = DateTime.sort(rows, (r) => r.At)"));
    // A key no sort ranks by, a JSON key and one the checker cannot type:
    // what replaces it, and for the last the key converted for each.
    let replaced = "the retired spelling `sort` is replaced by `Number.sort`, `Text.sort`, `Date.sort` or `DateTime.sort`, the sort of what its function answers";
    assert_eq!(respelled("  ranked = sort(rows, (r) => r.Done)"), (None, false, format!("{replaced}, and it answers a boolean")));
    assert_eq!(
        respelled("  ranked = sort(rows, (r) => j)"),
        (None, false, format!("{replaced}, and it answers a JSON value: it is a structured value and nothing describes its shape, and no function reads inside a JSON value, so a sort cannot rank by it"))
    );
    let (fixed, _, message) = respelled("  ranked = sort(rows, (r) => j.x, { order: \"desc\" })");
    assert_eq!(fixed, None);
    assert_eq!(
        message,
        format!("{replaced}, and the checker does not know what it answers: convert the key first; a member whose key does not read as the type goes last — for numbers `Number.sort(rows, (r) => Number.parse(j.x), {{ order: \"desc\" }})`, for text `Text.sort(rows, (r) => \"${{j.x}}\", {{ order: \"desc\" }})`, for dates `Date.sort(rows, (r) => Date.parse(j.x), {{ order: \"desc\" }})` or for date and times `DateTime.sort(rows, (r) => DateTime.parse(j.x), {{ order: \"desc\" }})`")
    );
    let remedies: Vec<&str> = message.split('`').skip(1).step_by(2).filter(|r| r.contains('(')).collect();
    assert_eq!(remedies.len(), 4);
    for remedy in remedies {
        assert_eq!(errors(&format!("  ranked = {remedy}")), vec![], "{remedy}");
    }
    assert_eq!(respelled("  ranked = sort(rows, (r) => null)").2, format!("{replaced}, and it never answers a value, so there is nothing to rank the members by"));
}

/// Review 3: the keyed sort's rename covers exactly `sort`, in a closure
/// inside `map` and in a statement with settings.
#[test]
fn a_keyed_sort_in_a_map_is_respelled_in_place() {
    let body = "  groups = [rows, rows]\n  lines = map(groups, (g) => sort(g, (r) => r.score))";
    let d = refused(body);
    assert_eq!(applied(body, &d), "  groups = [rows, rows]\n  lines = map(groups, (g) => Number.sort(g, (r) => r.score))");
    assert_eq!(d.fix.as_ref().unwrap().get("safe"), None);
    assert_eq!(errors(&applied(body, &d)), vec![]);
}

#[test]
fn a_statement_sort_with_settings_is_respelled_in_place() {
    let body = "  ranked = sort(rows, (r) => r.score, { order: \"desc\" })";
    let d = refused(body);
    assert_eq!(applied(body, &d), "  ranked = Number.sort(rows, (r) => r.score, { order: \"desc\" })");
    let nested = "  top = first(sort(rows, (r) => r.score, { order: \"desc\" }))";
    let d = refused(nested);
    assert_eq!(applied(nested, &d), "  top = first(Number.sort(rows, (r) => r.score, { order: \"desc\" }))");
}

/// A settings mistake on the retired `sort` is refused as retired alone;
/// the settings mistake is the renamed call's.
#[test]
fn a_retired_sort_with_a_settings_mistake_is_refused_once() {
    for (body, renamed) in [
        ("  s = sort(xs, { order: n })", "  s = Number.sort(xs, { order: n })"),
        ("  s = sort(xs, (x) => x, { limit: 3 })", "  s = Number.sort(xs, (x) => x, { limit: 3 })"),
        ("  s = sort(rows, (r) => r.score, { order: \"DESC\" })", "  s = Number.sort(rows, (r) => r.score, { order: \"DESC\" })"),
    ] {
        let found = told(body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_SPELLING"], "{body}: {found:?}");
        let fixed = applied(body, &found[0]);
        assert_eq!(fixed, renamed);
        assert_eq!(codes(&fixed), ["MOV_COLLECTION_OP_CONFIG"], "{fixed}");
        assert_eq!(errors(&fixed)[0].1, "`Number.sort`'s settings are `{ order: \"asc\" }` or `{ order: \"desc\" }`, written in place");
    }
}

/// `sort` in another letter case, or the tree's own names, is refused as
/// retired in one pass: renamed where the rename writes the current call.
#[test]
fn sort_in_another_spelling_is_refused_as_retired() {
    for (body, renamed) in [
        ("  s = Sort(xs)", Some("  s = Number.sort(xs)")),
        ("  s = SORT(ys)", Some("  s = Text.sort(ys)")),
        ("  s = SORT(xs, { order: \"desc\" })", Some("  s = Number.sort(xs, { order: \"desc\" })")),
        ("  s = SORT(xs, DESC)", Some("  s = Number.sort(xs, { order: \"desc\" })")),
        ("  s = SORTBY(rows, { order: \"desc\" }, (r) => r.score)", Some("  s = Number.sort(rows, (r) => r.score, { order: \"desc\" })")),
    ] {
        let found = told(body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_SPELLING"], "{body}: {found:?}");
        assert_eq!(found[0].fix.as_ref().map(|_| applied(body, &found[0])).as_deref(), renamed, "{body}: {}", found[0].message);
        assert!(!found[0].message.contains("written `sort`"), "{}", found[0].message);
    }
    // `sort` stays a reserved word: no name takes it.
    assert!(codes("  sort = 1\n  s = sort").iter().any(|c| *c == "MOV_V5_HIDES_BUILTIN"), "{:?}", codes("  sort = 1\n  s = sort"));
}

/// Each remedy a retired sort's message prints checks clean, over every
/// list.
#[test]
fn every_retired_sort_remedy_checks_clean() {
    let mut tried = 0;
    for list in LISTS {
        let d = refused(&format!("  s = sort({list})"));
        if let Some(fix) = &d.fix {
            let fixed = applied(&format!("  s = sort({list})"), &d);
            assert!(fix["edits"][0]["text"].as_str().unwrap().ends_with(".sort"), "{list}");
            assert_eq!(errors(&fixed), vec![], "{fixed}");
            continue;
        }
        for remedy in remedies_of(&d.message) {
            assert!(remedy.contains(&format!("map({list},")), "{}", d.message);
            assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{}\n{remedy}", d.message);
            tried += 1;
        }
    }
    // `j.items`: one per successor.
    assert_eq!(tried, 4);
}

/// The older forms of the retired sort (`SORT(xs, DESC)`, the field key
/// ``SORT(rows, `score`)``, the tree's `SORTBY(rows, settings, f)`) are
/// upgraded as 0.16 upgraded them, now to the typed sort in one fix: the
/// whole call, its arguments as the parser writes them, by the sort of the
/// members' type (or of what the key answers). Safe where the plain rename
/// is (text only: a sort of numbers or dates is asked for); the message names
/// the whole call.
#[test]
fn the_older_sort_forms_are_written_whole_as_the_typed_sort() {
    for (old, now, safe) in [
        ("SORT(xs, DESC)", "Number.sort(xs, { order: \"desc\" })", false),
        ("SORT(ys, asc)", "Text.sort(ys, { order: \"asc\" })", true),
        ("SORT(ds, DESC)", "Date.sort(ds, { order: \"desc\" })", false),
        ("SORT(dts, DESC)", "DateTime.sort(dts, { order: \"desc\" })", false),
        ("SORT(rows, `score`, DESC)", "Number.sort(rows, (r) => r.score, { order: \"desc\" })", false),
        ("SORT(rows, `Name`)", "Text.sort(rows, (r) => r.Name)", true),
        ("SORT(rows, Close, ASC)", "Date.sort(rows, (r) => r.Close, { order: \"asc\" })", false),
        ("SORT(rows, `At`)", "DateTime.sort(rows, (r) => r.At)", false),
        ("SORTBY(rows, { order: \"desc\" }, (r) => r.score)", "Number.sort(rows, (r) => r.score, { order: \"desc\" })", false),
        ("SORTBY(rows, (r) => r.Name)", "Text.sort(rows, (r) => r.Name)", true),
    ] {
        let body = format!("  s = {old}");
        let (fixed, fix_safe, message) = respelled(&body);
        assert_eq!(fixed.as_deref(), Some(format!("  s = {now}").as_str()), "{old}: {message}");
        assert_eq!(fix_safe, safe, "{old}");
        assert!(message.contains(&format!("is written `{now}`")), "{old}: {message}");
        assert!(!message.contains("`sort`") && !message.contains("`sort("), "{message}");
        assert_eq!(errors(&format!("  s = {now}")), vec![], "{now}");
        assert_eq!(told(&body).len(), 1, "{body}: {:?}", told(&body));
    }
    assert_eq!(
        respelled("  s = SORT(xs, DESC)").2,
        format!("the retired spelling `SORT` of a list of numbers is written `Number.sort(xs, {{ order: \"desc\" }})`{NAN_SORTED}")
    );
    assert_eq!(
        respelled("  s = SORT(rows, `score`, DESC)").2,
        format!("the retired spelling `SORT` by a key that answers numbers is written `Number.sort(rows, (r) => r.score, {{ order: \"desc\" }})`{NAN_SORTED}")
    );
}

/// An older field key read an outer variable of its name first, and the
/// rewrite reads the member's field: the fix is asked where such a name
/// (or the parameter `r`) is in scope.
#[test]
fn the_old_field_key_is_upgraded_unasked_only_where_no_variable_hides_the_field() {
    assert!(respelled("  s = SORT(rows, `Name`, DESC)").1);
    assert!(!respelled("  Name = \"a\"\n  s = SORT(rows, `Name`, DESC)").1);
    assert!(!respelled("  r = 3\n  s = SORT(rows, `Name`)").1);
    assert!(respelled("  s = SORT(rows, `Name`)\n  if (t == \"a\") {\n    Name = \"b\"\n  }").1);
    // A key that answers numbers is the sort of numbers, which is asked for.
    assert!(!respelled("  s = SORT(rows, `score`, DESC)").1);
}

/// Where the checker cannot type the members or the key, an older form
/// gets no fix, and each successor's remedy is the whole call in the
/// current form, which checks clean in the program.
#[test]
fn an_older_sort_form_the_checker_cannot_type_prints_whole_calls() {
    let replaced = "the retired spelling `SORT` is replaced by `Number.sort` for a list of numbers, `Text.sort` for a list of text, `Date.sort` for a list of dates or `DateTime.sort` for a list of date and times";
    let (fixed, _, message) = respelled("  s = SORT(j.items, DESC)");
    assert_eq!(fixed, None);
    assert_eq!(
        message,
        format!("{replaced}, and the checker does not know what this list's members are: convert them first; a member that does not read as one of them goes last — for numbers `Number.sort(map(j.items, (x) => Number.parse(x)), {{ order: \"desc\" }})`, for text `Text.sort(map(j.items, (x) => \"${{x}}\"), {{ order: \"desc\" }})`, for dates `Date.sort(map(j.items, (x) => Date.parse(x)), {{ order: \"desc\" }})` or for date and times `DateTime.sort(map(j.items, (x) => DateTime.parse(x)), {{ order: \"desc\" }})`")
    );
    let remedies = remedies_of(&message);
    assert_eq!(remedies.len(), 4);
    for remedy in remedies {
        assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{remedy}");
    }
    let (fixed, _, message) = respelled("  s = SORT(jl, `x`, DESC)");
    assert_eq!(fixed, None);
    assert_eq!(
        message,
        "the retired spelling `SORT` is replaced by `Number.sort`, `Text.sort`, `Date.sort` or `DateTime.sort`, the sort of what its key answers, and the checker does not know what it answers: convert the key first; a member whose key does not read as the type goes last — for numbers `Number.sort(jl, (r) => Number.parse(r.x), { order: \"desc\" })`, for text `Text.sort(jl, (r) => \"${r.x}\", { order: \"desc\" })`, for dates `Date.sort(jl, (r) => Date.parse(r.x), { order: \"desc\" })` or for date and times `DateTime.sort(jl, (r) => DateTime.parse(r.x), { order: \"desc\" })`"
    );
    let remedies: Vec<&str> = message.split('`').skip(1).step_by(2).filter(|r| r.contains('(')).collect();
    assert_eq!(remedies.len(), 4);
    for remedy in remedies {
        assert_eq!(errors(&format!("  s = {remedy}")), vec![], "{remedy}");
    }
    // Members that are no records, or a field they lack: what replaces it
    // by name, no call printed.
    for body in ["  s = SORT(xs, `score`)", "  s = SORT(rows, `nope`)"] {
        let (fixed, _, message) = respelled(body);
        assert_eq!((fixed, message.as_str()), (None, replaced), "{body}");
    }
}

/// Inside walk brackets an older form is written whole as outside them.
#[test]
fn an_older_sort_form_inside_walk_brackets_is_written_whole() {
    let in_brackets = |call: &str| format!("  s = count(co-[o:Orders WHERE (first({call}) ?? 0) > 3]->)");
    let body = in_brackets("SORT(o.Scores, DESC)");
    let d = refused(&body);
    let fixed = applied(&body, &d);
    assert_eq!(fixed, in_brackets("Number.sort(o.Scores, { order: \"desc\" })"));
    assert_eq!(d.fix.as_ref().unwrap().get("safe"), None);
    assert_eq!(errors(&fixed), vec![], "{fixed}");
}

/// `source` with the one retired-sort finding's fix made (lines and columns
/// from 1, columns in UTF-16 units, as `listen-fire upgrade` reads them), and
/// that fix's safe marker.
fn fixed_whole(source: &str) -> (String, bool) {
    let found: Vec<Diagnostic> = check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap().into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{source:?}: {found:#?}");
    let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{source:?}: no fix: {}", found[0].message));
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut starts = vec![0usize];
    starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
    let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
    let mut edits: Vec<(usize, usize, &str)> = fix["edits"].as_array().unwrap().iter().map(|e| (offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap())).collect();
    edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
    let mut result = units;
    for (from, to, text) in edits {
        result.splice(from..to, text.encode_utf16());
    }
    (String::from_utf16(&result).unwrap(), fix["safe"] == true)
}

/// A keyed retired sort wherever a program can write one gets its fix, its
/// callee read off the parser's tree: as a whole statement, a bound value,
/// a returned value, inside `map`'s function and as another call's
/// argument; with Windows line endings, a character of more than one UTF-16
/// unit before it on its line, and its call split over lines. Each fixed
/// program is compared whole and checks clean.
#[test]
fn a_keyed_sort_is_fixed_on_every_path_that_holds_one() {
    let function = |body: &str| format!("{HEAD}{body}\n}}\n");
    for (body, now) in [
        ("  Number.sort(rows, (r) => r.score)\n  sort(rows, (r) => r.score)\n  return 1", "  Number.sort(rows, (r) => r.score)\n  Number.sort(rows, (r) => r.score)\n  return 1"),
        ("  out = sort(rows, (r) => r.score)\n  return out", "  out = Number.sort(rows, (r) => r.score)\n  return out"),
        ("  return sort(rows, (r) => r.score)", "  return Number.sort(rows, (r) => r.score)"),
        ("  out = map([rows], (g) => sort(g, (r) => r.Name))\n  return out", "  out = map([rows], (g) => Text.sort(g, (r) => r.Name))\n  return out"),
        ("  out = count(sort(rows, (r) => r.Close))\n  return out", "  out = count(Date.sort(rows, (r) => r.Close))\n  return out"),
        ("  out = { \"\u{1F600}é\": sort(rows, (r) => r.score) }\n  return out", "  out = { \"\u{1F600}é\": Number.sort(rows, (r) => r.score) }\n  return out"),
        ("  out = sort(\n    rows,\n    (r) => r.score,\n    { order: \"desc\" }\n  )\n  return out", "  out = Number.sort(\n    rows,\n    (r) => r.score,\n    { order: \"desc\" }\n  )\n  return out"),
        ("  out = sort (rows, (r) => r.score)\n  return out", "  out = Number.sort (rows, (r) => r.score)\n  return out"),
        ("  out = SORTBY(\n    rows,\n    { order: \"desc\" },\n    (r) => r.score\n  )\n  return out", "  out = Number.sort(rows, (r) => r.score, { order: \"desc\" })\n  return out"),
        ("  out = \"\u{1F600}\" == t ? SORT(rows, `score`) : []\n  return out", "  out = \"\u{1F600}\" == t ? Number.sort(rows, (r) => r.score) : []\n  return out"),
    ] {
        for line_end in ["\n", "\r\n"] {
            let source = function(body).replace('\n', line_end);
            let (fixed, safe) = fixed_whole(&source);
            assert_eq!(fixed, function(now).replace('\n', line_end), "{body:?}");
            assert_eq!(safe, !now.contains("Number.sort") && !now.contains("Date.sort"), "{body:?}");
            let after: Vec<Diagnostic> = check_source(&fixed, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap().into_iter().filter(|d| d.severity != Some(Severity::Info) && d.code != "MOV_HOP_FILTER_ENGINE").collect();
            assert!(after.is_empty(), "{fixed:?}: {after:#?}");
        }
    }
}

/// `body` with every retired spelling's fix made, pass after pass, as
/// `listen-fire upgrade --all` makes them, until none is left.
fn upgraded_body(body: &str) -> String {
    let mut body = body.to_string();
    for _ in 0..4 {
        let found: Vec<Diagnostic> = check(&body).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
        if found.is_empty() {
            return body;
        }
        let source = source(&body);
        let units: Vec<u16> = source.encode_utf16().collect();
        let mut starts = vec![0usize];
        starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
        let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        for d in &found {
            let fix = d.fix.as_ref().unwrap_or_else(|| panic!("{body}: no fix for {}", d.message));
            for e in fix["edits"].as_array().unwrap() {
                let (from, to) = (offset(&e["span"]["start"]), offset(&e["span"]["end"]));
                if edits.iter().all(|(f, t, _)| to <= *f || from >= *t) {
                    edits.push((from, to, e["text"].as_str().unwrap().to_string()));
                }
            }
        }
        edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
        let mut result = units;
        for (from, to, text) in edits {
            result.splice(from..to, text.encode_utf16());
        }
        let whole = String::from_utf16(&result).unwrap();
        body = whole.strip_prefix(HEAD).and_then(|rest| rest.strip_suffix("\n  return 1\n}\n")).unwrap_or_else(|| panic!("{whole}")).to_string();
    }
    panic!("{body}: fixes did not settle")
}

/// Retired calls inside one another each get their fix: the upgrade writes
/// every one, and the program it writes checks clean.
#[test]
fn nested_retired_sorts_are_each_fixed() {
    for (body, now) in [
        ("  s = sort(map(sort(xs), (x) => x * 2))", "  s = Number.sort(map(Number.sort(xs), (x) => x * 2))"),
        ("  s = List.max(sort(xs))", "  s = Number.largest(Number.sort(xs))"),
        ("  s = sort(rs, (r) => List.sum(r.ys))", "  s = Number.sort(rs, (r) => Number.sum(r.ys))"),
        ("  s = SORT(map(SORT(xs, DESC), (x) => x * 2), ASC)", "  s = Number.sort(map(Number.sort(xs, { order: \"desc\" }), (x) => x * 2), { order: \"asc\" })"),
        ("  s = SORTBY(map(rows, (r) => r), { order: \"desc\" }, (r) => r.score)", "  s = Number.sort(map(rows, (r) => r), (r) => r.score, { order: \"desc\" })"),
        ("  s = SORT(map(rows, (r) => r), `Name`)", "  s = Text.sort(map(rows, (r) => r), (r) => r.Name)"),
    ] {
        let fixed = upgraded_body(body);
        assert_eq!(fixed, now, "{body}");
        assert_eq!(errors(&fixed), vec![], "{fixed}");
    }
}


/// What the deleted judgement of the old sort refused (a sort of one value,
/// MOV_SORT_NOT_COLLECTION; a sort over a walk's records, MOV_SORT_KEY_ON_WALK)
/// a typed sort refuses too, each with a true message: one value is no list
/// of its type, a field read off one record inside walk brackets is one
/// value, and a walk's records are no members a sort ranks by themselves.
/// A walk read for a field is the list of its values, and sorts.
#[test]
fn a_typed_sort_of_one_value_or_of_a_walk_is_refused() {
    let one = |sort: &str, of: &str, is: &str| vec![("MOV_BUILTIN_ARG_TYPE", format!("{sort}'s 'list' takes a list of {of}, and this is {is} — {sort}(list, order?)"))];
    assert_eq!(errors("  s = Number.sort(5)"), one("Number.sort", "numbers", "number"));
    assert_eq!(errors("  s = Number.sort(n)"), one("Number.sort", "numbers", "number"));
    assert_eq!(errors("  s = Text.sort(t)"), one("Text.sort", "text", "text"));
    assert_eq!(errors("  s = count(co-[o:Orders WHERE (first(Number.sort(o.Amount)) ?? 0) > 1]->)"), one("Number.sort", "numbers", "number"));
    assert_eq!(errors("  s = Number.sort(co-[o:Orders]->.Amount)"), vec![]);
    let records = vec![("MOV_BUILTIN_ARG_TYPE", "Number.sort takes a list of numbers, and this list's members are Order".to_string())];
    assert_eq!(errors("  s = Number.sort(co-[o:Orders]->)"), records);
    assert_eq!(errors("  orders = co-[o:Orders]->\n  s = Number.sort(orders)"), records);
    assert_eq!(codes("  s = Number.sort(co-[o:Orders]->, (r) => r.Amount)"), ["MOV_SORT_KEY_ON_WALK"]);
}


// ── A value written as text (0.17): `Text.from` retired, `File.from` and `fail` take text ──

/// `body` with every fix the check offers made at once, as one pass of
/// `listen-fire upgrade --all` makes them.
fn all_applied(body: &str) -> String {
    let source = source(body);
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut starts = vec![0usize];
    starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
    let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for d in check(body) {
        for e in d.fix.as_ref().map_or(&Vec::new(), |f| f["edits"].as_array().unwrap()).clone() {
            edits.push((offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap().to_string()));
        }
    }
    edits.sort_by_key(|(from, to, _)| std::cmp::Reverse((*from, *to)));
    let mut result = units;
    for (from, to, text) in edits {
        result.splice(from..to, text.encode_utf16());
    }
    let whole = String::from_utf16(&result).unwrap();
    whole.strip_prefix(HEAD).and_then(|rest| rest.strip_suffix("\n  return 1\n}\n")).unwrap_or_else(|| panic!("{whole}")).to_string()
}

fn is_safe(d: &Diagnostic) -> bool {
    d.fix.as_ref().is_some_and(|f| f.get("safe") == Some(&serde_json::Value::Bool(true)))
}

/// Each call a message prints between backquotes after "write", put in
/// the program after `before`, checks clean.
fn printed_calls_check_clean(message: &str, before: &str) -> usize {
    let Some((_, printed)) = message.split_once(": write") else { return 0 };
    let printed = printed.split("; the old call").next().unwrap();
    let calls: Vec<&str> = printed.split('`').skip(1).step_by(2).collect();
    for call in &calls {
        let body = format!("{before}  s = {call}");
        assert_eq!(errors(&body), vec![], "{message}\n{body}");
    }
    calls.len()
}

#[test]
fn text_from_is_respelled_by_what_it_is_given() {
    for (before, after, safe) in [
        ("  s = Text.from(\"a\")", "  s = \"a\"", true),
        ("  s = Text.from(t)", "  s = t", true),
        ("  s = Text.from(2)", "  s = Number.toText(2)", false),
        ("  s = Text.from(n)", "  s = Number.toText(n)", false),
        ("  s = Text.from(true)", "  s = Boolean.toText(true)", false),
        ("  s = Text.from(flag)", "  s = Boolean.toText(flag)", false),
        ("  s = Text.from(@current_date)", "  s = Date.format(@current_date, \"YYYY-MM-DD\")", false),
        ("  s = Text.from(day)", "  s = Date.format(day, \"YYYY-MM-DD\")", false),
        ("  s = Text.from(@current_timestamp)", "  s = DateTime.toIso(@current_timestamp)", false),
        ("  s = Text.from(stamp)", "  s = DateTime.toIso(stamp)", false),
        // A nested call as the argument is left as it is written.
        ("  s = Text.from(Number.sum(xs))", "  s = Number.toText(Number.sum(xs))", false),
        ("  s = Text.from(Text.upper(t))", "  s = Text.upper(t)", true),
        // A date and time's text is text: the value itself, unasked.
        ("  s = Text.from(DateTime.toIso(stamp))", "  s = DateTime.toIso(stamp)", true),
        // Parentheses stay where an operator around the call would read the
        // argument otherwise.
        ("  s = Text.from(t ?? \"a\") == \"b\"", "  s = (t ?? \"a\") == \"b\"", true),
        ("  s = Text.from(t ?? \"a\")", "  s = t ?? \"a\"", true),
        // A multi-byte character before the call, and a call over lines.
        ("  s = [\"é😀\", Text.from(n)]", "  s = [\"é😀\", Number.toText(n)]", false),
        ("  s = Text.from(\n    n\n  )", "  s = Number.toText(\n    n\n  )", false),
        ("  s = Text.from(\n    day\n  )", "  s = Date.format(\n    day, \"YYYY-MM-DD\"\n  )", false),
    ] {
        let d = refused(before);
        assert_eq!(told(before).len(), 1, "{before}: one diagnostic");
        assert_eq!(is_safe(&d), safe, "{before}: {d:?}");
        assert_eq!(applied(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{before}");
    }
    assert_eq!(refused("  s = Text.from(2)").message, format!("the retired spelling `Text.from` of a number is written `Number.toText(2)`{EMPTY_NUMBER_WRITTEN}"));
    assert_eq!(refused("  s = Text.from(flag)").message, format!("the retired spelling `Text.from` of a boolean is written `Boolean.toText(flag)`{EMPTY_BOOLEAN_WRITTEN}"));
    assert_eq!(refused("  s = Text.from(t)").message, "the retired spelling `Text.from` of text is written `t`");
    assert_eq!(refused("  s = Text.from(day)").message, format!("the retired spelling `Text.from` of a date is written `Date.format(day, \"YYYY-MM-DD\")`{EMPTY_DATE_WRITTEN}"));
    assert_eq!(
        refused("  s = Text.from(stamp)").message,
        "the retired spelling `Text.from` of a date and time is written `DateTime.toIso(stamp)`; the old call kept the text as it was held, where `DateTime.toIso` writes it in UTC, so `listen-fire upgrade --all` applies it"
    );
}

#[test]
fn a_text_from_of_a_value_that_may_be_absent_upgrades_clean() {
    for (before, after) in [
        ("  s = Text.from(Number.smallest(xs)) ?? \"\"", "  s = Number.toText(Number.smallest(xs)) ?? \"\""),
        ("  s = Text.from(Number.average(xs)) ?? \"\"", "  s = Number.toText(Number.average(xs)) ?? \"\""),
    ] {
        let d = refused(before);
        assert!(!is_safe(&d), "{before}: a number is asked for, whether or not it may be absent");
        assert_eq!(applied(before, &d), after);
        assert_eq!(errors(after), vec![], "{after}");
    }
    assert_eq!(type_of("  s = Text.from(Number.smallest(xs))", "s"), type_of("  s = Number.toText(Number.smallest(xs))", "s"));
    // A date is asked for however it is made: the type says it, not the call.
    let d = refused("  s = Text.from(Date.earliest(ds)) ?? \"\"");
    assert!(!is_safe(&d));
    assert_eq!(applied("  s = Text.from(Date.earliest(ds)) ?? \"\"", &d), "  s = Date.format(Date.earliest(ds), \"YYYY-MM-DD\") ?? \"\"");
}

/// Two on one line, and one inside another: each its own fix, made together.
#[test]
fn text_from_twice_and_nested_upgrade_together() {
    for (before, after) in [
        ("  s = [Text.from(n), Text.from(flag)]", "  s = [Number.toText(n), Boolean.toText(flag)]"),
        ("  s = Text.from(Text.from(n))", "  s = Number.toText(n)"),
        ("  s = Text.from(Text.from(Text.from(day)))", "  s = Date.format(day, \"YYYY-MM-DD\")"),
        ("  s = map(xs, (x) => Text.from(x))", "  s = map(xs, (x) => Number.toText(x))"),
        // Under `--all`, a date and time handed to `File.from` through the
        // retired call ends as its UTC text.
        ("  f = File.from(Text.from(stamp), \"text\")", "  f = File.from(DateTime.toIso(stamp), \"text\")"),
    ] {
        assert_eq!(all_applied(before), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
    }
}

#[test]
fn text_from_of_what_has_no_text_of_its_own_is_said_with_no_fix() {
    let replaced = "the retired spelling `Text.from` is replaced by the value itself for text, `Number.toText` for a number, `Boolean.toText` for a boolean, `Date.format(…, \"YYYY-MM-DD\")` for a date or `DateTime.toIso` for a date and time";
    for (body, what) in [
        ("  s = Text.from(xs)", "this is a list"),
        ("  s = Text.from(rec)", "this is a dict"),
        ("  s = Text.from(only(co-[o:Orders]->))", "this is a record"),
        ("  s = Text.from(n > 1 ? t : n)", "this is number | text"),
    ] {
        let found = told(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert_eq!(found[0].message, format!("{replaced}, and {what}"), "{body}");
        assert!(found[0].fix.is_none(), "{body}");
    }
    // A JSON value gets no conversion: the opaque value rule refuses it, as
    // it does for every function, and no retirement is said of it.
    assert_eq!(codes("  s = Text.from(j)"), vec!["MOV_JSON_OPAQUE"]);
    // `ai`'s answer has no type: each function named for a type refuses
    // it (tests/untyped_refused.rs), so none is printed over it; its text
    // is written by interpolation, which checks clean.
    let body = "  w = j.a\n  s = Text.from(w)";
    let d = refused(body);
    assert!(d.fix.is_none());
    assert_eq!(
        d.message,
        format!("{replaced}, and the checker does not know what this value is: read it into its type first, or write `\"${{w}}\"`, which writes an absent value as empty text")
    );
    assert_eq!(errors("  w = j.a\n  s = \"${w}\""), vec![]);
}

#[test]
fn file_from_and_fail_take_text() {
    for body in [
        "  f = File.from(\"a\", \"text\")",
        "  f = File.from(t, \"text\")",
        "  f = File.from(only(co-[o:Orders]->.Status) ?? \"x\", \"text\")",
        "  f = File.from(\"${n} items\", \"text\")",
        "  s = Number.smallest(xs) ?? fail(\"none\")",
        "  s = Number.smallest(xs) ?? fail(\"${n} none\")",
        "  if (n > 1) {\n    fail(\"no\")\n  }",
        "  if (n > 1) {\n    fail(t)\n  }",
    ] {
        assert_eq!(errors(body), vec![], "{body}");
    }
    // A value the checker cannot type is refused, with no fix
    // (tests/untyped_refused.rs).
    for body in ["  w = j.a\n  if (n > 1) {\n    fail(w)\n  }", "  w = j.a\n  f = File.from(w, \"text\")"] {
        let found = told(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert!(found[0].code == "MOV_BUILTIN_ARG_TYPE" && found[0].fix.is_none() && found[0].message.contains("the checker cannot tell what this is"), "{body}: {}", found[0].message);
    }
    for (before, after, message, safe) in [
        ("  f = File.from(2, \"text\")", "  f = File.from(Number.toText(2), \"text\")", "File.from takes text, and this is a number: write it as text first — `File.from(Number.toText(2), \"text\")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it", false),
        ("  f = File.from(day, \"text\")", "  f = File.from(Date.format(day, \"YYYY-MM-DD\"), \"text\")", "File.from takes text, and this is a date: write it as text first — `File.from(Date.format(day, \"YYYY-MM-DD\"), \"text\")`; the old call wrote a date field that holds an empty text as that empty text, where `Date.format` answers absent for it, so `listen-fire upgrade --all` applies it", false),
        ("  s = Number.smallest(xs) ?? fail(2)", "  s = Number.smallest(xs) ?? fail(Number.toText(2))", "fail takes text, and this is a number: write it as text first — `fail(Number.toText(2))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it", false),
        ("  s = map(xs, (x) => x > 1 ? x : fail(x))", "  s = map(xs, (x) => x > 1 ? x : fail(Number.toText(x)))", "fail takes text, and this is a number: write it as text first — `fail(Number.toText(x))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it", false),
        ("  if (n > 1) {\n    fail(n)\n  }", "  if (n > 1) {\n    fail(Number.toText(n))\n  }", "fail takes text, and this is a number: write it as text first — `fail(Number.toText(n))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it", false),
        ("  if (n > 1) {\n    fail(flag)\n  }", "  if (n > 1) {\n    fail(Boolean.toText(flag))\n  }", "fail takes text, and this is a boolean: write it as text first — `fail(Boolean.toText(flag))`; the old call wrote a boolean field that holds an empty text as that empty text, where `Boolean.toText` writes \"false\", so `listen-fire upgrade --all` applies it", false),
        (
            "  if (n > 1) {\n    fail(stamp)\n  }",
            "  if (n > 1) {\n    fail(DateTime.toIso(stamp))\n  }",
            "fail takes text, and this is a date and time: write it as text first — `fail(DateTime.toIso(stamp))`; the old call kept the text as it was held, where `DateTime.toIso` writes it in UTC, so `listen-fire upgrade --all` applies it",
            false,
        ),
        (
            "  f = File.from(stamp, \"text\")",
            "  f = File.from(DateTime.toIso(stamp), \"text\")",
            "File.from takes text, and this is a date and time: write it as text first — `File.from(DateTime.toIso(stamp), \"text\")`; the old call kept the text as it was held, where `DateTime.toIso` writes it in UTC, so `listen-fire upgrade --all` applies it",
            false,
        ),
        ("  if (n > 1) {\n    fail(Number.smallest(xs))\n  }", "  if (n > 1) {\n    fail(Number.toText(Number.smallest(xs)))\n  }", "fail takes text, and this is a number: write it as text first — `fail(Number.toText(Number.smallest(xs)))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it", false),
    ] {
        let found = told(before);
        assert_eq!(found.len(), 1, "{before}: {found:#?}");
        let d = &found[0];
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_BUILTIN_ARG_TYPE", message), "{before}");
        assert_eq!(is_safe(d), safe, "{before}");
        assert_eq!(applied(before, d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
        // `x` stands for the closure's number in one row.
        assert_eq!(printed_calls_check_clean(message, "  x = 1\n"), 1, "{message}");
    }
    for (body, message) in [
        ("  f = File.from(ys, \"text\")", "File.from takes text, and this is a list: join it first — `File.from(Text.join(ys, \"\\n\"), \"text\")`"),
        ("  f = File.from(xs, \"text\")", "File.from takes text, and this is a list: join it first — `File.from(Text.join(map(xs, (x) => Number.toText(x)), \"\\n\"), \"text\")`"),
        ("  f = File.from(rec, \"text\")", "File.from takes text, and this is a dict: write it out first — `File.from(Json.stringify(rec), \"text\")`"),
        ("  f = File.from(only(co-[o:Orders]->), \"text\")", "File.from takes text, and this is a record: write out the fields it should hold first, with `Json.stringify` of a dict of them"),
        ("  f = File.from({ a: 1 }, \"text\")", "File.from takes text, and this is a dict: write it out first — `File.from(Json.stringify({ a: 1 }), \"text\")`"),
        ("  f = File.from(n > 1 ? t : n, \"text\")", "File.from takes text, and this is number | text"),
        ("  f = File.from(rs, \"text\")", "File.from takes text, and this is a list"),
        ("  if (n > 1) {\n    fail(ys)\n  }", "fail takes text, and this is a list: join it first — `fail(Text.join(ys, \", \"))`"),
        ("  if (n > 1) {\n    fail(rec)\n  }", "fail takes text, and this is a dict: write it out first — `fail(Json.stringify(rec))`"),
        ("  s = Number.smallest(xs) ?? fail(ds)", "fail takes text, and this is a list: join it first — `fail(Text.join(map(ds, (x) => Date.format(x, \"YYYY-MM-DD\")), \", \"))`"),
    ] {
        let found = told(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert_eq!((found[0].code.as_str(), found[0].message.as_str()), ("MOV_BUILTIN_ARG_TYPE", message), "{body}");
        assert!(found[0].fix.is_none(), "{body}");
        if let Some((_, call)) = message.rsplit_once(" — `") {
            let call = call.trim_end_matches('`');
            let check = if call.starts_with("fail(") { format!("  if (n > 1) {{\n    {call}\n  }}") } else { format!("  f = {call}") };
            assert_eq!(errors(&check), vec![], "{check}");
        }
    }
    // A JSON value is the opaque value rule's, in both forms of `fail`.
    for body in ["  f = File.from(j, \"text\")", "  s = Number.smallest(xs) ?? fail(j)", "  if (n > 1) {\n    fail(j)\n  }"] {
        assert_eq!(codes(body), vec!["MOV_JSON_OPAQUE"], "{body}");
    }
}

/// `DateTime.toIso` answers text (brought forward from Task 6.5), so its
/// rewrite of a date and time checks clean wherever text is taken.
#[test]
fn to_iso_answers_text() {
    assert_eq!(type_of("  t = DateTime.toIso(@current_timestamp)", "t"), "text");
    assert_eq!(type_of("  t = DateTime.toIso(stamp)", "t"), "text");
    assert_eq!(errors("  f = File.from(DateTime.toIso(stamp), \"text\")"), vec![]);
    assert_eq!(errors("  if (n > 1) {\n    fail(DateTime.toIso(stamp))\n  }"), vec![]);
}

/// `go`'s body beside a program function that answers a list of text, so a
/// call to it is hoisted out of the slot it is written in.
fn with_parts(body: &str) -> String {
    format!("{}function parts(t: <text>) {{\n  return Text.split(t, \",\")\n}}\n", source(body))
}

fn told_with_parts(body: &str) -> Vec<Diagnostic> {
    let source = with_parts(body);
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info))
        .collect()
}

/// The remedy quotes the argument as written, whether it is a call the
/// checker hoists, a name with spaces around it, or a name in parentheses;
/// each printed remedy, put in the program, checks clean. Where the hoisted
/// call is only part of the argument, the remedy is printed over the
/// author's text, the call as written.
#[test]
fn a_remedy_quotes_a_hoisted_call_spaces_and_parentheses_as_written() {
    for (body, remedy) in [
        ("  s = Number.sum(parts(t))", Some("map(parts(t), (x) => Number.parse(x))")),
        ("  s = Number.sum( ys )", Some("map(ys, (x) => Number.parse(x))")),
        ("  s = Number.sum((ys))", Some("map((ys), (x) => Number.parse(x))")),
        ("  s = List.sum(parts(t))", Some("Number.sum(map(parts(t), (x) => Number.parse(x)))")),
    ] {
        let found = told_with_parts(body);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        let printed = remedies_of(&found[0].message);
        assert_eq!(printed.iter().map(String::as_str).collect::<Vec<_>>(), remedy.into_iter().collect::<Vec<_>>(), "{body}: {}", found[0].message);
        for remedy in printed {
            let substituted = if body.contains("List.sum") { format!("  s = {remedy}") } else { format!("  s = Number.sum({remedy})") };
            assert!(told_with_parts(&substituted).is_empty(), "{substituted}: {:?}", told_with_parts(&substituted));
        }
    }
    // Inside a larger argument both quote the author's text, which checks
    // clean (`fold_over_conditional.rs` holds every fold and conditional).
    for (body, remedy) in [
        ("  s = Number.sum(flag ? parts(t) : ys)", Some("map(flag ? parts(t) : ys, (x) => Number.parse(x))")),
        ("  s = List.sum(flag ? parts(t) : ys)", Some("Number.sum(map(flag ? parts(t) : ys, (x) => Number.parse(x)))")),
    ] {
        let found = told_with_parts(body);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        let printed = remedies_of(&found[0].message);
        assert_eq!(printed.iter().map(String::as_str).collect::<Vec<_>>(), remedy.into_iter().collect::<Vec<_>>(), "{body}: {}", found[0].message);
        for remedy in printed {
            let substituted = if body.contains("List.sum") { format!("  s = {remedy}") } else { format!("  s = Number.sum({remedy})") };
            assert!(told_with_parts(&substituted).is_empty(), "{substituted}: {:?}", told_with_parts(&substituted));
        }
    }
}

/// A list's length and existence, rewritten to `count`: the result checks
/// clean for a list that may be absent as for any other.
#[test]
fn a_length_and_an_existence_of_a_list_check_clean_once_counted_even_where_it_may_be_absent() {
    let mut counted = 0;
    for list in ["xs", "ys", "co-[o:Orders]->.Scores", "(n > 1 ? xs : null)", "co-[o:Orders]->.Opt"] {
        for call in ["Text.length", "LENGTH", "length", "EXISTS"] {
            let body = format!("  s = {call}({list})");
            let found: Vec<Diagnostic> = check(&body).into_iter().filter(|d| d.fix.is_some()).collect();
            if found.is_empty() {
                continue;
            }
            assert_eq!(found.len(), 1, "{body}: {found:#?}");
            let after = applied(&body, &found[0]);
            // `EXISTS` of a walk's field is the parser's `!= null`, a
            // different refusal.
            if after.contains("count") {
                assert_eq!(errors(&after), vec![], "{body} -> {after}");
                counted += 1;
            }
        }
    }
    assert!(counted >= 8, "{counted}");
}

/// An unknown function draws the unknown name and nothing else, and a name
/// bound to a refused fold keeps its own checks, its type being known (a
/// fold answers a number, whatever its spelling or its argument) and draws
/// no cascade where it is not (a call with no type).
#[test]
fn what_follows_a_refused_call_is_judged_as_far_as_its_type_is_known() {
    assert_eq!(codes("  s = nope()"), ["MOV_NAME_UNRESOLVED"]);
    assert_eq!(codes("  s = nope() + 1"), ["MOV_FUNCTION_UNKNOWN"]);
    for list in ["xs", "ys"] {
        assert_eq!(codes(&format!("  total = List.sum({list})\n  s = total + 1")), ["MOV_V5_SPELLING"], "{list}");
    }
    // The type is known: the consumer's own refusal is drawn beside the retired spelling's.
    assert_eq!(codes("  total = List.sum(xs)\n  s = Text.lower(total)"), ["MOV_V5_SPELLING", "MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  total = List.sum(xs)\n  s = Text.from(total)"), ["MOV_V5_SPELLING", "MOV_V5_SPELLING"]);
    assert_eq!(codes("  total = List.sum(ys)\n  s = Text.lower(total)"), ["MOV_V5_SPELLING", "MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  total = List.sum(t)\n  s = total + 1"), ["MOV_V5_SPELLING"]);
    assert_eq!(codes("  total = List.sum(t)\n  s = Text.lower(total)"), ["MOV_V5_SPELLING", "MOV_BUILTIN_ARG_TYPE"]);
    // The type is not known (the removed `ai`, which has none): nothing else is said.
    assert_eq!(codes("  total = ai(\"p\")\n  s = Text.lower(total)"), ["MOV_V5_SPELLING"]);
    assert_eq!(codes("  total = ai(\"p\")\n  s = total + 1"), ["MOV_V5_SPELLING"]);
}
