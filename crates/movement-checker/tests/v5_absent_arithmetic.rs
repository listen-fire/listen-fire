//! A number computed from a value that may be absent is refused
//! (MOV_ABSENT_REQUIRED): `+ - * / %`, unary minus, a built-in's number
//! parameter (`Number.round(n)`), and a fold over a list that may hold an
//! absent member (`Number.sum`, `Number.average`, `Number.smallest`, `Number.largest`). The engine
//! reads an absent value as 0 there, so the run computed a number nobody
//! meant; TypeScript refuses `n + 1` on `number | undefined` for the same
//! reason. A `!= null` guard, a guard clause that leaves, `coalesce`, and `?:`
//! each clear it; a fold's list is cleared by `List.compact` or a `coalesce`
//! map. The TypeScript twin is
//! checker/__test__/v5_absent_arithmetic.unit.test.ts, same programs, same
//! messages.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"contractVersion":3,"adapters":{"crm":{"canFire":true,"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{"crm_cred":{"positions":{"company":{"properties":{"name":"text"},"edges":{}}},"collections":{"companies":{"target":"company"}}}}}},"credentials":{"crm_cred":{"adapters":["crm"]}},"plugins":{}}"#;

const SEE: &str = " (see handbook: front#maybe-absent)";
const MAYBE: &str = "number | null";

fn absent(body: &str) -> Vec<(&'static str, String)> {
    let source = format!("import {{ crm }} from adapters\nimport {{ crm_cred }} from credentials\nc = connect crm using crm_cred\nfunction go(t: <text>, xs: <number[]>) {{\n{body}\n}}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let diagnostics = check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    diagnostics
        .into_iter()
        .filter(|d| d.code == "MOV_ABSENT_REQUIRED")
        .map(|d| (if d.severity.is_none() { "error" } else { "warning" }, d.message))
        .collect()
}

fn guarded(name: &str) -> String {
    format!("Guard it ('if ({name} != null) {{ … }}'), or fall back to a value that is always there ('{name} ?? 0').{SEE}")
}

fn unnamed() -> String {
    format!("Guard it with a '!= null' test, or fall back to a value that is always there ('… ?? 0').{SEE}")
}

fn none() -> Vec<(&'static str, String)> {
    Vec::new()
}

#[test]
fn under_5_an_operator_refuses_an_operand_that_may_be_absent_on_either_side() {
    assert_eq!(
        absent("  n = Number.parse(t)\n  m = n + 1"),
        vec![("error", format!("'n' may be absent ({MAYBE}), and '+' needs a number on both sides (it reads an absent value as 0). {}", guarded("n")))]
    );
    assert_eq!(
        absent("  n = Number.parse(t)\n  m = 2 * n"),
        vec![("error", format!("'n' may be absent ({MAYBE}), and '*' needs a number on both sides (it reads an absent value as 0). {}", guarded("n")))]
    );
    assert_eq!(
        absent("  m = first(xs) % 2"),
        vec![("error", format!("This value may be absent ({MAYBE}), and '%' needs a number on both sides (it reads an absent value as 0). {}", unnamed()))]
    );
}

#[test]
fn under_5_unary_minus_refuses_one() {
    assert_eq!(
        absent("  m = -Number.parse(t)"),
        vec![("error", format!("This value may be absent ({MAYBE}), and unary '-' needs a number (it reads an absent value as 0). {}", unnamed()))]
    );
}

#[test]
fn under_5_a_builtins_number_parameter_refuses_one() {
    assert_eq!(
        absent("  n = Number.parse(t)\n  m = Number.round(n)"),
        vec![("error", format!("'n' may be absent ({MAYBE}), and Number.round's 'number' takes a number. {}", guarded("n")))]
    );
}

#[test]
fn under_5_a_fold_refuses_a_list_that_may_hold_an_absent_member() {
    assert_eq!(
        absent("  ys = map(xs, (x) => Number.parse(t))\n  s = Number.sum(ys)"),
        vec![("error", format!("'ys' may hold an absent member ({MAYBE}), and Number.sum reads an absent member as 0. Drop the absent members first ('Number.sum(List.compact(ys))' or 'Number.sum(filter(ys, (x) => x != null))'), or fill them ('Number.sum(map(ys, (x) => x ?? 0))').{SEE}"))]
    );
    assert_eq!(absent("  ys = map(xs, (x) => Number.parse(t))\n  s = Number.largest(ys)").len(), 1);
}

#[test]
fn under_5_a_guard_a_guard_clause_that_leaves_coalesce_and_the_conditional_each_clear_it() {
    assert_eq!(absent("  n = Number.parse(t)\n  if (n != null) {\n    m = n + 1\n  }"), none());
    assert_eq!(absent("  n = Number.parse(t)\n  if (n == null) {\n    fail(\"no number\")\n  }\n  m = -n"), none());
    assert_eq!(absent("  m = Number.round(coalesce(Number.parse(t), 0)) + 1"), none());
    assert_eq!(absent("  n = Number.parse(t)\n  m = n != null ? n * 2 : 0"), none());
}

#[test]
fn under_5_a_folds_list_is_cleared_by_dropping_or_filling_its_absent_members() {
    assert_eq!(absent("  ys = map(xs, (x) => Number.parse(t))\n  s = Number.sum(List.compact(ys))"), none());
    assert_eq!(absent("  ys = map(xs, (x) => Number.parse(t))\n  s = Number.average(map(ys, (y) => coalesce(y, 0)))"), none());
    assert_eq!(absent("  s = Number.sum(xs) + count(xs)"), none());
}
