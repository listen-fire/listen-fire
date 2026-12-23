//! `fail(…)` inside an expression (a value that never
//! arrives, TypeScript's `never`) and a typed sort by a function key, through
//! the Rust checker.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::{CheckOptions, Diagnostic};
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
    format!("{HEAD_V5}function need(s: <text>) {{\n  return s\n}}\nfunction go(t: <text>, xs: <text[]>, co: <crm-[:company]->>) {{\n{body}\n}}\n")
}
fn old_form(body: &str) -> String {
    format!("{HEAD_OLD}movement go(t: <text>, xs: <text[]>, co: <crm-[:company]->>) {{\n{body}\n}}\n")
}


/// A body with `m` a text that may be absent.
fn with_m(body: &str) -> String {
    current_form(&format!("  m = first(xs)\n{body}"))
}

fn clean(body: &str) {
    let source = with_m(body);
    assert_eq!(codes(&source), Vec::<String>::new(), "{source}\n{:#?}", check(&source));
}

fn refused(body: &str, code: &str) {
    let source = with_m(body);
    assert!(codes(&source).contains(&code.to_string()), "{source}\n{:#?}", check(&source));
}

const WRITE: &str = "  need(x)";

#[test]
fn fail_is_a_value_that_never_arrives() {
    // The control: a maybe-absent value into a required field.
    refused(&format!("  x = m\n{WRITE}"), "MOV_CALL_ARG_TYPE");
    // A union with a value that never arrives is its other member.
    clean(&format!("  x = coalesce(m, fail(\"no m\"))\n{WRITE}"));
    clean(&format!("  x = m != null ? m : fail(\"no m\")\n{WRITE}"));
    clean(&format!("  x = m == null ? fail(\"no m\") : m\n{WRITE}"));
    clean("  need(coalesce(m, fail(\"no m\")))");
    // Its other member keeps its own kind: a number is refused as a name.
    refused("  n = m != null ? 1 : fail(\"no m\")\n  need(n)", "MOV_CALL_ARG_TYPE");
    // Never written anywhere but where it fails: it fits every type.
    clean("  y = Text.upper(fail(\"stop\"))");
}

#[test]
fn code_after_an_arm_that_only_fails_knows_the_condition() {
    clean("  y = m != null ? m : fail(\"no m\")\n  need(m)");
    clean("  y = m == null ? fail(\"no m\") : 1\n  need(m)");
    clean("  y = coalesce(m, fail(\"no m\"))\n  need(m)");
    // Without the failing arm nothing is known below.
    refused("  y = m != null ? m : \"none\"\n  need(m)", "MOV_CALL_ARG_TYPE");
}

#[test]
fn fail_inside_an_expression_is_not_refused_as_not_yet_read() {
    let refused = codes(&current_form("  x = coalesce(t, fail(\"no\"))"));
    assert!(refused.is_empty(), "{refused:?}");
}


const ROWS: &str = "  rows = List.from(crm-[:companies]->)";

#[test]
fn sort_by_a_function_key() {
    clean(&format!("{ROWS}\n  x = Text.sort(rows, (r) => Text.lower(r.name), {{ order: \"desc\" }})"));
    clean(&format!("{ROWS}\n  x = Number.sort(rows, (r) => r.score)"));
    clean(&format!("{ROWS}\n  k = (r: <crm-[:company]->>) => r.score\n  x = Number.sort(rows, k)"));
    // The members come back as themselves: a record's field reads off one.
    clean(&format!("{ROWS}\n  top = first(Number.sort(rows, (r) => r.score, {{ order: \"desc\" }}))\n  need(coalesce(top?.name, fail(\"no top\")))"));
    // Plain values by a computed key.
    clean("  x = Number.sort(xs, (s) => Text.length(s))");
    // The key reads the member through its parameter, so an outer name never hides a field.
    clean(&format!("{ROWS}\n  name = \"z\"\n  x = Text.sort(rows, (r) => r.name)"));
}

#[test]
fn sort_refuses_a_key_with_no_order() {
    // Keyed by the member itself is the plain sort, whose members are held
    // to its type.
    refused(&format!("{ROWS}\n  x = Number.sort(rows, (r) => r)\n  y = 1"), "MOV_BUILTIN_ARG_TYPE");
    refused(&format!("{ROWS}\n  x = Number.sort(rows, (r) => co)"), "MOV_SORT_NEEDS_KEY");
    refused("  x = Text.sort(xs, (s) => Text.split(s, \",\"))", "MOV_ORDER_KEY_MULTI");
    refused("  x = Text.sort(xs, (s) => s, { order: \"down\" })", "MOV_COLLECTION_OP_CONFIG");
    refused("  x = Number.sort(xs, (s) => Text.length(s), { order: \"down\" })", "MOV_COLLECTION_OP_CONFIG");
    refused("  x = Number.sort(xs, (s) => Text.length(s), { by: \"desc\" })", "MOV_COLLECTION_OP_CONFIG");
    refused("  x = Number.sort(xs, (s) => Text.length(s), 3)", "MOV_BUILTIN_ARGS");
    // The tree's name is an old spelling of the retired `sort`.
    refused("  x = SORTBY(xs, (s) => Text.length(s))", "MOV_V5_SPELLING");
}

/// The safe marker on the fix of the retired `SORT`'s finding.
fn fix_safe(source: &str) -> bool {
    let found = check(source);
    let finding = found.iter().find(|d| d.code == "MOV_V5_SPELLING" && d.message.contains("`SORT`")).unwrap_or_else(|| panic!("{source}\n{found:#?}"));
    finding.fix.as_ref().unwrap_or_else(|| panic!("{}", finding.message))["safe"] == serde_json::Value::Bool(true)
}

/// The old field key (``SORT(rows, `name`, DESC)``) upgrades, as in 0.16, to
/// a function reading the field, now by the typed sort of what the field
/// holds, in one fix; unasked only where no variable hides the field, and
/// only for text (a sort of numbers is asked for: a number field holding text
/// was compared as text, and a number that is not one sat among the others).
#[test]
fn the_old_field_key_upgrades_to_a_function_safe_only_where_no_variable_hides_the_field() {
    let old = old_form("  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `name`, DESC)");
    let fixed = upgraded(&old);
    assert!(fixed.contains("x = Text.sort(rows, (r) => r.name, { order: \"desc\" })"), "{fixed}");
    assert_eq!(codes(&fixed), Vec::<String>::new(), "{fixed}");
    assert!(fix_safe(&old));
    // An outer `name` was what the old key read: the rewrite reads the field.
    assert!(!fix_safe(&old_form("  name = \"a\"\n  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `name`, DESC)")));
    // So was an outer `r`, which the rewrite's parameter would hide.
    assert!(!fix_safe(&old_form("  r = 3\n  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `name`)")));
    // A name bound elsewhere, out of scope at the sort, changes nothing.
    assert!(fix_safe(&old_form("  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `name`)\n  if t == \"a\" {\n    name = \"b\"\n  }")));
    // A key that answers numbers is the sort of numbers, asked for.
    let numbers = old_form("  rows = COLLECT(crm-[:companies]->)\n  x = SORT(rows, `score`, DESC)");
    assert!(upgraded(&numbers).contains("x = Number.sort(rows, (r) => r.score, { order: \"desc\" })"));
    assert!(!fix_safe(&numbers));
}
