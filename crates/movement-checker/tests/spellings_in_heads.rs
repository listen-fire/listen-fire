//! Inside a block head every spelling gets what it gets inside a walk's
//! brackets in an ordinary slot: the same code, message and fix, the fix's
//! edits at the right places in the file, one finding per respelling.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text","Data":"json","Scores":{"kind":"list","of":"number"}},"edges":{"Items":{"target":"Order"}}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(source: &str) -> Vec<Diagnostic> {
    // The read off the connection is warned as filtered here (hop_read.rs
    // pins that warning); these rows are about something else.
    check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").collect()
}

/// Each kind of place a walk is written: an ordinary slot first, then every
/// kind of block head; `walk` the walk's text.
fn places(walk: &str) -> Vec<(&'static str, String)> {
    let f = |body: String| format!("{PRELUDE}function go(n: <number>) {{\n{body}\n  return 1\n}}\n");
    vec![
        ("slot", f(format!("  x = {walk}"))),
        ("listen", format!("{PRELUDE}listen to {walk} fire Took {{\n  return 1\n}}\n")),
        ("await", f(format!("  r = await {walk}"))),
        ("block statement", f(format!("  {walk} {{\n    x = 1\n  }}"))),
        ("block value", f(format!("  b = {walk} {{\n    return 1\n  }}"))),
        ("lazy", f(format!("  l = lazy {walk}\n  c = count(l)"))),
        ("graph walk", f(format!("  g = graph {{ os: {walk} }}"))),
        ("write target", f(format!("  v = write {walk} {{ Note: \"x\" }}"))),
    ]
}

/// The spellings surveyed: an expression in a hop's WHERE. Every one but
/// the last `CURRENT` is an old spelling a slot refuses.
const SPELLINGS: &[(&str, &str)] = &[
    ("walk word, capitals (0.15, safe)", "LOWER(o.Note) == \"a\""),
    ("walk word, lower case (0.15, safe)", "abs(o.Amount) > 1"),
    ("retired canonical name", "SUM(o.Scores) > 1"),
    ("`!` reach (meaning changed)", "!o.Amount == 1"),
    ("List.sum, members untyped", "List.sum(o.Data) > 1"),
    ("List.avg, members untyped", "List.avg(o.Data) > 1"),
    ("List.min, members untyped", "List.min(o.Data) > 1"),
    ("List.max, members untyped", "List.max(o.Data) > 1"),
    ("List.sum, unknown field", "List.sum(o.Missing) > 1"),
    ("List.max, members text", "List.max(o.Note) > 1"),
    ("walk word, mixed case", "Lower(o.Note) == \"a\""),
    // A namespaced call in the wrong letter case: refused as outside the
    // brackets (`a_wrong_letter_case_reads_as_outside_the_brackets`).
    ("wrong letter case", "number.sum(o.Scores) > 1"),
    ("wrong letter case, a retired fold", "list.sum(o.Data) > 1"),
    ("wrong letter case, a walk word's function", "text.lower(o.Note) == \"a\""),
    ("wrong letter case, the tree's own name", "NUMBER.SUM(o.Scores) > 1"),
    // The retired `sort`, plain and with its settings, and in capitals.
    ("retired sort", "first(sort(o.Scores)) == 1"),
    ("retired sort, settings", "first(sort(o.Scores,{order:\"desc\"})) == 1"),
    ("retired sort, capitals", "first(SORT(o.Scores)) == 1"),
    // Current spellings: clean everywhere.
    ("current", "Number.sum(o.Scores) > 1"),
    ("current exists of a list", "exists(o.Scores)"),
];

/// The rows of `SPELLINGS` that are current spellings.
const CURRENT: usize = 2;

/// A diagnostic as a place-free fact: its code, message, and each edit as
/// (the text it replaces, the text it writes), plus whether it is safe.
type Fact = (String, String, Vec<(String, String)>, bool);

fn text_at(source: &str, span: &serde_json::Value) -> String {
    // Lines and columns from 1, columns in UTF-16 units.
    let units: Vec<u16> = source.encode_utf16().collect();
    let offset = |p: &serde_json::Value| {
        let (line, col) = (p["line"].as_u64().unwrap() as usize, p["col"].as_u64().unwrap() as usize);
        let line_start = units.split(|&u| u == u16::from(b'\n')).take(line - 1).map(|l| l.len() + 1).sum::<usize>();
        line_start + col - 1
    };
    String::from_utf16(&units[offset(&span["start"])..offset(&span["end"])]).unwrap()
}

/// What `source` says of its spellings: the spelling codes and the
/// arity errors a respelling replaces.
fn facts(source: &str) -> Vec<Fact> {
    let mut out: Vec<Fact> = check(source)
        .into_iter()
        .filter(|d| d.code.starts_with("MOV_V5_") || d.code == "MOV_BUILTIN_ARGS")
        .map(|d| {
            let span = serde_json::to_value(d.span).unwrap();
            let mut edits = vec![("@".to_string(), text_at(source, &span))];
            let mut safe = false;
            if let Some(fix) = &d.fix {
                safe = fix.get("safe") == Some(&serde_json::Value::Bool(true));
                for e in fix["edits"].as_array().unwrap() {
                    edits.push((text_at(source, &e["span"]), e["text"].as_str().unwrap().to_string()));
                }
            }
            (d.code, d.message, edits, safe)
        })
        .collect();
    out.sort();
    out
}

fn show(found: &[Fact]) -> String {
    if found.is_empty() {
        return "clean".into();
    }
    found.iter().map(|(code, message, _, safe)| format!("{code}{}: {message}", if *safe { " (safe)" } else { "" })).collect::<Vec<_>>().join(" | ")
}

/// Every walk surveyed: (what it shows, the walk).
fn walks() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (class, expression) in SPELLINGS {
        out.push((format!("{class} [WHERE]"), format!("co-[o:Orders WHERE {expression}]->")));
        // An ORDER BY key: the expression's left operand.
        let key = expression.split(' ').next().unwrap_or(expression);
        out.push((format!("{class} [ORDER BY]"), format!("co-[o:Orders ORDER BY {key}]->")));
    }
    out.push(("text with characters of two units before it".into(), "co-[o:Orders WHERE o.Note == \"é😀\" && LOWER(o.Note) == \"a\"]->".into()));
    out.push(("an outside-walk word in a hop's config".into(), "co-[o:Orders {v: TRUE}]->".into()));
    out.push(("two on one line".into(), "co-[o:Orders WHERE LOWER(o.Note) == \"a\" && TRIM(o.Note) == \"b\"]->".into()));
    out.push(("two over two lines".into(), "co-[o:Orders WHERE LOWER(o.Note) == \"a\"\n    && TRIM(o.Note) == \"b\"]->".into()));
    out.push(("a typed and a parsed one over two lines".into(), "co-[o:Orders WHERE List.sum(o.Scores) > 1\n    && LOWER(o.Note) == \"a\"]->".into()));
    out.push(("a round with places over two lines".into(), "co-[o:Orders WHERE Number.round(o.Amount, 2) > 1\n    && ROUND(o.Amount, 1) > 2]->".into()));
    out
}

/// What each place says of each spelling. Printed with `--nocapture`;
/// every head says what the slot says, an old spelling is refused and a
/// current one is clean.
#[test]
fn every_head_says_of_a_spelling_what_a_slot_says() {
    let mut mismatches = Vec::new();
    for (i, (class, walk)) in walks().into_iter().enumerate() {
        let all = places(&walk);
        let slot = facts(&all[0].1);
        let current = (2 * (SPELLINGS.len() - CURRENT)..2 * SPELLINGS.len()).contains(&i);
        // `!`'s reach is a comparison's; an ORDER BY key has none.
        let refused = !current && !class.starts_with("`!` reach (meaning changed) [ORDER BY]");
        assert_eq!(slot.is_empty(), !refused, "{class} in a slot: {slot:?}");
        println!("{class} slot: {}", show(&slot));
        for (kind, source) in &all[1..] {
            let here = facts(source);
            let same = here == slot;
            println!("    {kind}: {}", if same { "same".to_string() } else { show(&here) });
            if !same {
                mismatches.push(format!("{class} in a {kind} head: {here:?}, a slot: {slot:?}"));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}


/// One finding per respelling, each at its own place, its fix changing only
/// its own call: on one line, over two, and after characters of two UTF-16
/// units.
#[test]
fn two_respellings_in_one_head_are_both_reported_where_they_are() {
    for walk in [
        "co-[o:Orders WHERE LOWER(o.Note) == \"a\" && TRIM(o.Note) == \"b\"]->",
        "co-[o:Orders WHERE LOWER(o.Note) == \"a\"\n    && TRIM(o.Note) == \"b\"]->",
        "co-[o:Orders WHERE o.Note == \"é😀\" && LOWER(o.Note) == \"a\"\n    && List.sum(o.Scores) > 1]->",
    ] {
        for (kind, source) in places(walk) {
            let found = facts(&source);
            assert_eq!(found.len(), 2, "{kind}: {found:#?}");
            for (_, message, edits, _) in &found {
                let (written, fixed) = (&edits[0].1, &edits[1].0);
                assert!(written.starts_with(fixed.as_str()), "{kind}: {message} at `{written}`, its fix at `{fixed}`");
                assert!(["LOWER", "TRIM", "List.sum"].contains(&fixed.as_str()), "{kind}: {edits:?}");
            }
        }
    }
}

/// A namespaced call in the wrong letter case says inside walk brackets, in a
/// slot and in every head, what it says outside them: the same code, message
/// and fix.
#[test]
fn a_wrong_letter_case_reads_as_outside_the_brackets() {
    for call in ["number.sum(o.Scores)", "list.sum(o.Data)", "list.sum(o.Scores)", "text.lower(o.Note)", "Text.Lower(o.Note)", "NUMBER.SUM(o.Scores)"] {
        let outside = facts(&format!("{PRELUDE}function go(o: <co-[:Orders]->>) {{\n  x = {call}\n  return 1\n}}\n"));
        assert_eq!(outside.len(), 1, "{call} outside: {outside:#?}");
        let (code, message, edits, safe) = &outside[0];
        for (kind, source) in places(&format!("co-[o:Orders WHERE {call} == 1]->")) {
            let inside = facts(&source);
            assert_eq!(inside.len(), 1, "{call} in a {kind}: {inside:#?}");
            assert_eq!((&inside[0].0, &inside[0].1, &inside[0].2[1..], inside[0].3), (code, message, &edits[1..], *safe), "{call} in a {kind}");
        }
    }
}

/// Review addition 1: a current spelling the typed rewrites key on
/// (`exists`, `count`, `Text.length`) stays clean in a slot, inside walk
/// brackets and in a head.
#[test]
fn a_current_spelling_the_typed_rewrites_read_is_clean() {
    let outside = format!("{PRELUDE}function go(xs: <number[]>, t: <text>) {{\n  a = exists(xs)\n  b = count(xs)\n  c = Text.length(t)\n  return a\n}}\n");
    assert_eq!(facts(&outside), vec![]);
    for predicate in ["exists(o.Scores)", "count(o.Scores) > 1", "Text.length(o.Note) > 1"] {
        for (kind, source) in places(&format!("co-[o:Orders WHERE {predicate}]->")) {
            assert_eq!(facts(&source), vec![], "{predicate} in a {kind}");
        }
    }
}

/// A program's own function called `round` is its own inside walk brackets
/// and in a head, as in a plain slot; `ROUND` is the built-in's old name
/// there too (scope is matched by letter case), refused as in a slot.
#[test]
fn a_programs_own_round_in_a_head_keeps_the_slot_rule() {
    let own = "function round(a: <number>, b: <number>) {\n  return a + b\n}\n";
    for (call, refused) in [("round(o.Amount, 2) > 1", false), ("ROUND(o.Amount, 2) > 1", true)] {
        for (kind, source) in places(&format!("co-[o:Orders WHERE {call}]->")) {
            let found = facts(&format!("{own}{source}"));
            assert_eq!(found.len(), usize::from(refused), "{call} in a {kind}: {found:#?}");
        }
    }
    let slot = format!("{own}function go() {{\n  x = ROUND(1, 2)\n  y = round(1, 2)\n  return x + y\n}}\n");
    let found = facts(&slot);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].2[0].1, "ROUND(1, 2)", "{found:#?}");
}

/// Review addition 2: a library's spelling diagnostic says what the typed
/// rewrite says (never "write `Number.round`", the call that is itself
/// refused), without a fix, as every library diagnostic.
#[test]
fn a_librarys_round_with_places_says_the_typed_remedy() {
    let library = "export function helper(n: <number>) {\n  return ROUND(n, 2)\n}";
    let files = serde_json::json!({ "lib/a": { "source": library } });
    let catalog = CatalogSnapshot::load(&format!(r#"{{"adapters":{{}},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)).unwrap();
    let found = check_source("import { helper } from \"lib/a\"\nfunction go() {\n  x = helper(1)\n  return x\n}\n", &catalog, options()).unwrap();
    let spelling: Vec<&Diagnostic> = found.iter().filter(|d| d.code.starts_with("MOV_V5_") || d.code == "MOV_BUILTIN_ARGS").collect();
    assert_eq!(spelling.len(), 1, "{found:#?}");
    assert_eq!(spelling[0].file.as_deref(), Some("lib/a"));
    assert!(spelling[0].message.ends_with("to keep 2 decimal places write `Number.toPrecision(n, 2)`"), "{}", spelling[0].message);
    assert!(spelling[0].fix.is_none());
}

/// Review addition 3: the calls whose arity error a library's typed refusal
/// replaced are the library's: the importer's own call at the same line,
/// column and offsets keeps its own diagnostic.
#[test]
fn a_librarys_replaced_arity_error_is_its_own() {
    let library = "# the same lines as the importer's\nexport function helper(n: <number>) {\n  return Number.round(n, n)\n}";
    let files = serde_json::json!({ "lib/a": { "source": library } });
    let catalog = CatalogSnapshot::load(&format!(r#"{{"adapters":{{}},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)).unwrap();
    // The same slot at the same place as the library's call, of a built-in
    // the typed rewrites do not judge: only the arity check speaks of it.
    let root = "import { helper } from \"lib/a\"\nfunction go(n: <number>) {\n  return Number.floor(n, n)\n}\nfunction h(n: <number>) {\n  return helper(n)\n}\n";
    let found = check_source(root, &catalog, options()).unwrap();
    let own: Vec<&Diagnostic> = found.iter().filter(|d| d.file.is_none() && d.code == "MOV_BUILTIN_ARGS").collect();
    assert_eq!(own.len(), 1, "{found:#?}");
}


/// A typed sort inside a hop's brackets reads as outside them, in a slot and
/// in a listen head alike: plain, it is clean (and evaluated: the engine's
/// `a_typed_sort_in_walk_brackets_is_evaluated`); its members held to its
/// type; by a function key, refused as any closure there is.
#[test]
fn a_typed_sort_in_brackets_reads_as_in_a_slot() {
    // What each place says, but what the place itself refuses (this catalog's
    // `Orders` announces nothing, so no listen on it fires).
    let said = |source: &str| -> Vec<(String, String)> {
        check(source).into_iter().filter(|d| d.code != "MOV_LISTEN_EDGE_NOT_LISTENABLE").map(|d| (d.code, d.message)).collect()
    };
    let cases: [(&str, &[(&str, &str)]); 4] = [
        ("(first(Number.sort(o.Scores, { order: \"desc\" })) ?? 0) > 3", &[]),
        ("(first(Text.sort([o.Note, \"m\"])) ?? \"\") == \"a\"", &[]),
        ("(first(Text.sort(o.Scores)) ?? \"\") == \"a\"", &[("MOV_BUILTIN_ARG_TYPE", "Text.sort takes a list of text, and this list's members are numbers; `Number.sort` takes such a list")]),
        ("(first(Number.sort(o.Scores, (x) => x * 2)) ?? 0) > 3", &[("MOV_EXPR_CLOSURE_POSITION", "a closure cannot be written here — bind it to a name first and pass the name")]),
    ];
    for (expression, expected) in cases {
        let expected: Vec<(String, String)> = expected.iter().map(|(c, m)| (c.to_string(), m.to_string())).collect();
        let all = places(&format!("co-[o:Orders WHERE {expression}]->"));
        for (place, source) in all.iter().filter(|(place, _)| matches!(*place, "slot" | "listen")) {
            assert_eq!(said(source), expected, "{place}: {expression}");
        }
    }
}


/// `source` with every fix taken, round after round as `upgrade --all`
/// takes them, applied as `upgrade` applies them (columns in UTF-16 units).
fn fixed(source: &str) -> String {
    let mut text = source.to_string();
    for _ in 0..5 {
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut line_starts = vec![0usize];
        line_starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
        let offset = |p: &serde_json::Value| line_starts[p["line"].as_u64().unwrap() as usize - 1] + p["col"].as_u64().unwrap() as usize - 1;
        for d in check(&text) {
            let Some(fix) = &d.fix else { continue };
            for e in fix["edits"].as_array().unwrap() {
                edits.push((offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap().to_string()));
            }
        }
        if edits.is_empty() {
            break;
        }
        edits.sort_by_key(|e| std::cmp::Reverse(e.0));
        let mut result = units.clone();
        for (from, to, written) in edits {
            result.splice(from..to, written.encode_utf16());
        }
        text = String::from_utf16(&result).unwrap();
    }
    text
}

/// Each shape a head is written in: its findings sit on the old spelling
/// (each finding's text begins with what its fix replaces), it is reported
/// once, and the fixed text is exactly the current spelling, which is clean.
/// The count is the findings expected: one per old spelling.
#[test]
fn every_shape_of_head_places_its_findings_and_fixes_them() {
    let f = |body: &str| format!("{PRELUDE}function go(n: <number>) {{\n{body}\n  return 1\n}}\n");
    // An await takes no timeout clause: a timeout is a race against a sleep.
    let mut shapes: Vec<(&str, String, usize)> = vec![
        ("a call root", f("  only(co-[o:Orders]->)-[i:Items WHERE LOWER(i.Note) == \"a\"]-> {\n    x = 1\n  }"), 1),
        ("a parenthesised root", f("  b = (co)-[o:Orders WHERE LOWER(o.Note) == \"a\"]-> {\n    return 1\n  }"), 1),
        ("an old spelling in the root", f("  only(co-[o:Orders WHERE LOWER(o.Note) == \"a\"]->)-[i:Items]-> {\n    x = 1\n  }"), 1),
        ("an old spelling in the root and the hops", f("  only(co-[o:Orders WHERE LOWER(o.Note) == \"a\"]->)-[i:Items WHERE TRIM(i.Note) == \"b\"]-> {\n    x = 1\n  }"), 2),
        ("a typed respelling in the root", f("  only(co-[o:Orders WHERE List.sum(o.Scores) > 1]->)-[i:Items]-> {\n    x = 1\n  }"), 1),
        ("an await for what arrives new", f("  r = await new co-[o:Orders WHERE LOWER(o.Note) == \"a\"]->"), 1),
        ("an await raced against a timeout", f("  r = race(() => {\n    o = await co-[o:Orders WHERE LOWER(o.Note) == \"a\"]->\n    return o\n  }, () => {\n    await sleep(1d)\n  })"), 1),
        ("a write target with fields after it", f("  v = write co-[o:Orders WHERE LOWER(o.Note) == \"a\"]-> { Note: TRIM(\"x\") }"), 2),
        ("several hops, the old spelling in the second", f("  co-[o:Orders]->-[i:Items WHERE LOWER(i.Note) == \"a\"]-> {\n    x = 1\n  }"), 1),
        ("several hops with a space between", f("  co-[o:Orders WHERE ABS(o.Amount) > 1]-> -[i:Items WHERE LOWER(i.Note) == \"a\"]-> {\n    x = 1\n  }"), 2),
        ("a nested walk in a hop's WHERE", f("  co-[o:Orders WHERE exists(o-[i:Items WHERE LOWER(i.Note) == \"a\"]->)]-> {\n    x = 1\n  }"), 1),
        ("a hop's configuration", f("  co-[o:Orders {v: TRUE, w: LOWER(\"A\")}]-> {\n    x = 1\n  }"), 2),
        ("a tab indented head", f("\tco-[o:Orders WHERE LOWER(o.Note) == \"a\"]-> {\n\t\tx = 1\n\t}"), 1),
        ("a listen head", format!("{PRELUDE}listen to co-[o:Orders WHERE LOWER(o.Note) == \"a\"]->-[i:Items WHERE TRIM(i.Note) == \"b\"]-> fire Took {{\n  return 1\n}}\n"), 2),
    ];
    let crlf: Vec<(&str, String, usize)> = shapes.iter().map(|(_, source, count)| ("the same with CRLF line endings", source.replace('\n', "\r\n"), *count)).collect();
    shapes.extend(crlf);
    let current = |text: &str| {
        [("LOWER(", "Text.lower("), ("TRIM(", "Text.trim("), ("ABS(", "Number.abs("), ("List.sum(", "Number.sum("), ("TRUE", "true")]
            .into_iter()
            .fold(text.to_string(), |text, (old, new)| text.replace(old, new))
    };
    for (shape, source, count) in shapes {
        let found = facts(&source);
        assert_eq!(found.len(), count, "{shape}: {source}\n{found:#?}");
        for (_, message, edits, _) in &found {
            let (written, fixed) = (&edits[0].1, &edits[1].0);
            assert!(written.starts_with(fixed.as_str()), "{shape}: {message} at `{written}`, its fix at `{fixed}`");
        }
        let after = fixed(&source);
        assert_eq!(after, current(&source), "{shape}");
        assert_eq!(facts(&after), vec![], "{shape}: {after}");
    }
}

/// A head is written on one line: a line break between two hops ends it, so
/// a comment (which runs to the line's end) cannot sit between them. The
/// block is refused before any spelling is read.
#[test]
fn a_line_break_between_hops_ends_the_head() {
    let source = format!("{PRELUDE}function go() {{\n  co-[o:Orders]-> # the orders\n    -[i:Items WHERE LOWER(i.Note) == \"a\"]-> {{\n    x = 1\n  }}\n  return 1\n}}\n");
    let refusal = check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_err();
    assert_eq!(refusal.message, "Expected '{' to open the traversal block, found end of line at line 4, column 31");
}

/// A type written as an address takes a hop's WHERE (a narrowed type:
/// `<co-[o:Orders WHERE o.Amount > 1]->>`), so its hops are read for old
/// spellings as a walk's in a slot: a parameter's type, a union's later
/// member, a node's declared edge. A retired fold there is refused with the
/// parser's message and no fix: the typed pass does not type a type's WHERE.
#[test]
fn a_type_address_says_of_a_spelling_what_a_slot_says() {
    let retired = "the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers";
    let sort = "the retired spelling `sort` is replaced by `Number.sort` for a list of numbers, `Text.sort` for a list of text, `Date.sort` for a list of dates or `DateTime.sort` for a list of date and times";
    for expression in ["LOWER(o.Note) == \"a\"", "abs(o.Amount) > 1", "!o.Amount == 1", "number.sum(o.Scores) > 1", "text.lower(o.Note) == \"a\"", "List.sum(o.Scores) > 1", "first(sort(o.Scores)) == 1"] {
        let walk = format!("co-[o:Orders WHERE {expression}]->");
        let slot: Vec<Fact> = if expression.starts_with("List.sum") {
            vec![("MOV_V5_SPELLING".into(), retired.into(), vec![("@".into(), "List.sum(o.Scores)".into())], false)]
        } else if expression.starts_with("first(sort") {
            vec![("MOV_V5_SPELLING".into(), sort.into(), vec![("@".into(), "sort(o.Scores)".into())], false)]
        } else {
            facts(&places(&walk)[0].1)
        };
        assert!(!slot.is_empty(), "{expression}");
        for (place, source) in [
            ("parameter", format!("{PRELUDE}function go(p: <{walk}>) {{\n  return 1\n}}\n")),
            ("union member", format!("{PRELUDE}function go(p: <co-[:Orders]-> | {walk}>) {{\n  return 1\n}}\n")),
            ("declared edge", format!("{PRELUDE}function go() {{\n  d = node {{\n    Title: \"t\"\n    os: <{walk}>\n  }}\n  return 1\n}}\n")),
        ] {
            assert_eq!(facts(&source), slot, "{expression} in a {place}");
            if slot.iter().all(|f| f.3) {
                let after = fixed(&source);
                assert_eq!(facts(&after), vec![], "{expression} in a {place}: {after}");
            }
        }
    }
}
