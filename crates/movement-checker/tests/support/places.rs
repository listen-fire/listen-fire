//! The harness the tests of what a call is given share: a catalog whose
//! `Orders` is listenable, each place a walk is written, and a fix made as
//! `listen-fire upgrade` makes it.
#![allow(dead_code)]

pub use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

pub const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text","Data":"json","Scores":{"kind":"list","of":"number"},"Tags":{"kind":"list","of":"text"},
    "MaybeTags":{"kind":"maybeAbsent","of":{"kind":"list","of":"text"}},"Status":{"kind":"enum","options":["open","paid"]},
    "Close":"date","At":"datetime","Done":"boolean"},"edges":{"Items":{"target":"Order"}}}},
  "collections":{"Orders":{"target":"Order","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

pub const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\n";
pub const PARAMS: &str = "t: <text>, n: <number>, xs: <number[]>, ys: <text[]>, rs: <{ a: number }[]>, ls: <text[][]>, j: <json>";

/// What a place that is not the one under test says of itself. `Orders`
/// is listenable, so a listen's and a wait's rules on their WHERE are
/// reached; it declares nothing it filters by, so a read's WHERE off the
/// connection is warned as run here (hop_read.rs pins that warning).
pub const UNRELATED: [&str; 3] = ["MOV_LAZY_RETIRED", "MOV_WRITE_READ_ONLY_EDGE", "MOV_HOP_FILTER_ENGINE"];

pub fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

pub fn told(source: &str) -> Vec<Diagnostic> {
    let found = check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found.into_iter().filter(|d| !UNRELATED.contains(&d.code.as_str())).collect()
}

pub fn slot(body: &str) -> String {
    format!("{PRELUDE}function go({PARAMS}) {{\n{body}\n  return 1\n}}\n")
}

/// Each place a walk is written: an ordinary slot, then every kind of block head.
pub fn places(walk: &str) -> Vec<(&'static str, String)> {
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

/// `source` with the diagnostic's fix made: lines and columns from 1,
/// columns in UTF-16 units.
pub fn applied(source: &str, d: &Diagnostic) -> String {
    let fix = d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"));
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
    String::from_utf16(&result).unwrap()
}

pub fn is_safe(d: &Diagnostic) -> bool {
    d.fix.as_ref().is_some_and(|fix| fix.get("safe") == Some(&serde_json::Value::Bool(true)))
}

/// What the fix replaces: the callee, and only it.
pub fn replaced(source: &str, d: &Diagnostic) -> Vec<String> {
    let fix = d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"));
    let lines: Vec<&str> = source.split('\n').collect();
    fix["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let (start, end) = (&e["span"]["start"], &e["span"]["end"]);
            assert_eq!(start["line"], end["line"]);
            let line: Vec<u16> = lines[start["line"].as_u64().unwrap() as usize - 1].encode_utf16().collect();
            String::from_utf16(&line[start["col"].as_u64().unwrap() as usize - 1..end["col"].as_u64().unwrap() as usize - 1]).unwrap()
        })
        .collect()
}


/// Each call `message` prints between backticks, `…` written as `value`,
/// substituted into a slot after `before`: each checks clean. The number
/// printed. A message names a call it prints only where it checks clean.
pub fn printed_calls_check_clean(message: &str, before: &str, value: &str) -> usize {
    printed_calls_check_clean_in(message, before, value, &|body| told(&slot(body)))
}

/// `printed_calls_check_clean`, each body checked by `check` (a test's own
/// program around it).
pub fn printed_calls_check_clean_in(message: &str, before: &str, value: &str, check: &dyn Fn(&str) -> Vec<Diagnostic>) -> usize {
    let calls: Vec<String> = message.split('`').skip(1).step_by(2).filter(|c| c.contains('(') || c.contains('?')).map(|c| c.replace('…', value)).collect();
    for call in &calls {
        let body = format!("{before}  s = {call}");
        let errors: Vec<Diagnostic> = check(&body).into_iter().filter(|d| d.severity.is_none()).collect();
        assert_eq!(errors, vec![], "{message}\n{body}");
    }
    calls.len()
}
