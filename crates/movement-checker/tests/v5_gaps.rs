//! Spine gaps of the current language's surface (plans/naming-rethink-2026-10-14/
//! 5_design.md), each through the Rust checker: the old form is
//! MOV_V5_SPELLING with a fix, and applying the fixes gives text that checks
//! as the current form does.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"attio":{"canFire":true,"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{"Acme CRM":{"positions":{"company":{"properties":{"name":"text","score":"number"},"edges":{}}},"collections":{"companies":{"target":"company"}},"writableRoots":{"companies":{"fields":{"name":"text"},"resultShape":{"externalId":"text","name":"text"}}}}}}},"credentials":{"Acme CRM":{"adapters":["attio"]}},"plugins":{}}"#;

fn check(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn codes(source: &str) -> Vec<String> {
    let mut codes: Vec<String> = check(source).into_iter().map(|d| d.code).collect();
    codes.sort();
    codes
}

fn offset(source: &str, at: &serde_json::Value) -> usize {
    let (line, col) = (at["line"].as_u64().unwrap() as usize, at["col"].as_u64().unwrap() as usize);
    source.split_inclusive('\n').take(line - 1).map(str::len).sum::<usize>() + col - 1
}

/// Applies every MOV_V5_SPELLING fix that does not overlap one taken
/// already, until none is left (the upgrade tool's loop).
fn upgraded(source: &str) -> String {
    let mut text = source.to_string();
    for _ in 0..8 {
        let found: Vec<Diagnostic> = check(&text).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
        if found.is_empty() {
            return text;
        }
        let mut taken: Vec<(usize, usize, String)> = Vec::new();
        for d in &found {
            let fix = d.fix.as_ref().unwrap_or_else(|| panic!("{text}: no fix for {}", d.message));
            for e in fix["edits"].as_array().unwrap() {
                let (s, t) = (offset(&text, &e["span"]["start"]), offset(&text, &e["span"]["end"]));
                if taken.iter().all(|(ts, te, _)| t <= *ts || s >= *te || (s == t && s == *ts && t == *te && false)) {
                    taken.push((s, t, e["text"].as_str().unwrap().to_string()));
                }
            }
        }
        taken.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        for (s, t, new) in taken {
            text.replace_range(s..t, &new);
        }
    }
    panic!("{text}: fixes did not settle")
}

const HEAD_V5: &str = "import { `@lf/attio` as attio } from adapters\nimport { `Acme CRM` } from credentials\ncrm = connect attio using `Acme CRM`\n";
const HEAD_OLD: &str = "import { attio } from adapters\nimport { `Acme CRM` } from credentials\ncrm = attio(credentials: `Acme CRM`)\n";

fn current_form(body: &str) -> String {
    format!("{HEAD_V5}function go(t: <text>, xs: <text[]>, co: <crm-[:company]->>) {{\n{body}\n}}\n")
}
fn old_form(body: &str) -> String {
    format!("{HEAD_OLD}movement go(t: <text>, xs: <text[]>, co: <crm-[:company]->>) {{\n{body}\n}}\n")
}

/// The old form is refused with fixes, and the fixed text checks as the current
/// form does.
fn same(new: &str, old: &str) {
    let (new, old) = (current_form(new), old_form(old));
    let want = codes(&new);
    assert!(want.iter().all(|c| !c.starts_with("MOV_UNKNOWN")), "{new}: {want:?}");
    let refused = check(&old);
    assert!(refused.iter().any(|d| d.code == "MOV_V5_SPELLING"), "{old}");
    let fixed = upgraded(&old);
    assert_eq!(codes(&fixed), want, "{old}\nupgraded to\n{fixed}\n{:#?}", check(&fixed));
}

#[test]
fn fail_is_the_error_statement() {
    same("  if (t == null) {\n    fail(\"no text\")\n  }\n  y = Text.upper(t)", "  if t == NULL {\n    ERROR(\"no text\")\n  }\n  y = UPPER(t)");
    same("  fail(\"always\")", "  ERROR(\"always\")");
    same("  if (t == null) { fail(\"no text\") }", "  if t == NULL { ERROR(\"no text\") }");
    let refused = check(&old_form("  ERROR(\"x\")"));
    let error = refused.iter().find(|d| d.message.contains("`ERROR`")).unwrap();
    assert_eq!(error.fix.as_ref().unwrap()["edits"][0]["text"], "fail");
    // Inside an expression it is a value that never arrives (v5_never_sort).
    assert!(!codes(&current_form("  x = coalesce(t, fail(\"no\"))")).contains(&"MOV_V5_NOT_YET".to_string()));
}

#[test]
fn is_inside_the_if_parentheses_narrows() {
    same("  y = 1\n  if (co is <crm-[:company]->>) {\n    n = co.name\n  }", "  y = 1\n  if co IS <crm-[:company]->> {\n    n = co.name\n  }");
    same(
        "  y = 1\n  if (co is <crm-[:company]->> && t != null) {\n    n = co.name\n  }",
        "  y = 1\n  if co IS <crm-[:company]->> AND t != NULL {\n    n = co.name\n  }",
    );
}

#[test]
fn closure_taking_built_ins_bind_in_v5_order() {
    same("  x = map(xs, (s) => Text.upper(s), { concurrency: 2 })", "  x = MAP(xs, { concurrency: 2 }, (s) => UPPER(s))");
    same("  x = map(xs, (s) => {\n    return Text.upper(s)\n  }, { concurrency: 2 })", "  x = MAP(xs, { concurrency: 2 }, (s) => {\n    return UPPER(s)\n  })");
    same("  map(xs, (s) => {\n    write crm-[:companies]-> { name: s }\n  }, { onError: \"warn\" })", "  MAP(xs, { onError: \"warn\" }, (s) => {\n    write crm-[:companies]-> { name: s }\n  })");
    same("  x = filter(xs, (s) => Text.length(s) > 0)", "  x = FILTER(xs, (s) => LENGTH(s) > 0)");
    same("  x = reduce(xs, (a, s) => a + Text.length(s), 0)", "  x = REDUCE(xs, 0, (a, s) => a + LENGTH(s))");
    same("  x = reduce(xs, (a: <number>, s: <text>) => a + Text.length(s), 0)", "  x = REDUCE(xs, 0, (a: <number>, s: <text>) => a + LENGTH(s))");
    same("  g = (a: <number>, s: <text>) => a + Text.length(s)\n  x = reduce(xs, g, 0)", "  g = (a: <number>, s: <text>) => a + LENGTH(s)\n  x = REDUCE(xs, 0, g)");
    same("  x = List.groupBy(xs, (s) => Text.lower(s))", "  x = GROUPBY(xs, (s) => LOWER(s))");
    same("  x = List.keyBy(xs, (s) => Text.lower(s))", "  x = KEYBY(xs, (s) => LOWER(s))");
    same("  x = count(List.keyBy(xs, (s) => Text.lower(s)))", "  x = COUNT(KEYBY(xs, (s) => LOWER(s)))");
    // A wrong argument still reads as the canonical call's.
    same("  x = reduce(xs, 0, (a, s) => a)", "  x = REDUCE(xs, (a, s) => a, 0)");
}

/// The retired `sort` and its tree name `SORT` are the sort of their
/// members' type, its older forms written whole (stdlib_per_type,
/// v5_never_sort).
#[test]
fn sort_with_no_key_or_by_itself() {
    same("  x = Text.sort(xs)", "  x = SORT(xs)");
    same("  x = first(Text.sort(xs))", "  x = FIRST(SORT(xs))");
    same("  x = Text.sort(xs, { order: \"desc\" })", "  x = sort(xs, { order: \"desc\" })");
    same("  x = Text.sort(xs, (s) => s, { order: \"desc\" })", "  x = sort(xs, (s) => s, { order: \"desc\" })");
    same("  x = Text.sort(xs, { order: \"desc\" })", "  x = SORT(xs, DESC)");
    // The old field key over the old head's connection: the upgrade
    // settles, the head and the key each rewritten.
    same(
        "  rows = List.from(crm-[:companies]->)\n  x = Number.sort(rows, (r) => r.score, { order: \"desc\" })",
        "  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `score`, DESC)",
    );
    let fixed = upgraded(&old_form("  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `score`, DESC)"));
    assert!(fixed.contains("  x = Number.sort(rows, (r) => r.score, { order: \"desc\" })"), "{fixed}");
}

#[test]
fn indexing_reads_in_every_slot() {
    same("  y = \"${xs[0]}\"", "  y = \"${AT(xs, 0)}\"");
    same("  write crm-[:companies]-> { name: xs[0] }", "  write crm-[:companies]-> { name: AT(xs, 0) }");
    same("  write crm-[:companies]-> { name: \"${xs[1]}!\" }", "  write crm-[:companies]-> { name: \"${AT(xs, 1)}!\" }");
}

#[test]
fn await_first_is_the_traversal_it_waits_on() {
    same("  q = co\n  x = await q-[:companies]->", "  q = co\n  x = await FIRST(q-[:companies]->)");
    same("  q = co\n  x = await q-[:companies]->", "  q = co\n  x = await first(q-[:companies]->)");
}

#[test]
fn callback_takes_a_deferred_call() {
    same("  x = callback(() => go(t, xs, co))", "  x = callback(go(t, xs, co))");
    same("  x = callback(() => {\n    y = 1\n  })", "  x = callback({\n    y = 1\n  })");
}

#[test]
fn a_backticked_credential_after_using() {
    same("  y = 1", "  y = 1");
    // The fix keeps a hyphenated adapter's backticks.
    let old = "import { `my-crm` } from adapters\nimport { `Acme CRM` } from credentials\ncrm = `my-crm`(credentials: `Acme CRM`)\n";
    let fix = check(old).into_iter().find(|d| d.message.contains("connect")).map(|d| d.fix.unwrap()["edits"][0]["text"].clone());
    assert_eq!(fix, Some(serde_json::json!("connect `my-crm` using `Acme CRM`")));
}
