//! `a ?? b` is `coalesce(a, b)`: typed as it is, chained left to right, and
//! never mixed with `||` or `&&` unparenthesised (TypeScript's rule).

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"manual":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"Invocation":{"properties":{"Text":{"kind":"maybeAbsent","of":"text"},"Other":{"kind":"maybeAbsent","of":"text"},"Count":{"kind":"maybeAbsent","of":"number"},"Tags":{"kind":"maybeAbsent","of":{"kind":"list","of":"text"}}},"edges":{}}},"collections":{"Invocations":{"target":"Invocation","readable":false,"listenable":true,"delivery":"connection"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn check(body: &str) -> Vec<Diagnostic> {
    let source = format!("function go(i: <manual-[:Invocations]->>) {{\n{body}\n}}\nlisten to manual-[:Invocations]-> fire go\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options).unwrap()
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

#[test]
fn it_is_typed_as_coalesce_is() {
    for (operator, call) in [
        ("  x = i.Text ?? []\n  return map(x, (n) => n)", "  x = coalesce(i.Text, [])\n  return map(x, (n) => n)"),
        ("  x = i.Count ?? \"n/a\"\n  return x + 1", "  x = coalesce(i.Count, \"n/a\")\n  return x + 1"),
        ("  x = i.Count ?? 0\n  return x + 1", "  x = coalesce(i.Count, 0)\n  return x + 1"),
        ("  x = i.Tags ?? []\n  return count(x)", "  x = coalesce(i.Tags, [])\n  return count(x)"),
        ("  x = i.Text ?? \"\"\n  return Text.upper(x)", "  x = coalesce(i.Text, \"\")\n  return Text.upper(x)"),
    ] {
        let (written, called) = (check(operator), check(call));
        assert_eq!(codes(&written), codes(&called), "{operator}: {written:?}");
        assert_eq!(written.iter().map(|d| &d.message).collect::<Vec<_>>(), called.iter().map(|d| &d.message).collect::<Vec<_>>());
    }
    let found = check("  x = i.Count ?? \"n/a\"\n  return x + 1");
    assert_eq!(codes(&found), ["MOV_ARITH_NON_NUMERIC"], "{found:?}");
    assert!(found[0].message.contains("number | text"), "{}", found[0].message);
}

#[test]
fn a_chain_reaches_each_operand_in_turn() {
    // Absent only where every operand may be: the last one is always there.
    let found = check("  x = i.Text ?? i.Other ?? \"none\"\n  return Text.upper(x)");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:?}");
    // Each operand reached joins the type, as coalesce's arguments do.
    let found = check("  x = i.Count ?? i.Text ?? 0\n  return x + 1");
    assert_eq!(codes(&found), ["MOV_ARITH_NON_NUMERIC"], "{found:?}");
    assert!(found[0].message.contains("number | text"), "{}", found[0].message);
    assert_eq!(found[0].message, check("  x = coalesce(i.Count, i.Text, 0)\n  return x + 1")[0].message);
}

#[test]
fn mixing_with_or_and_and_needs_parentheses() {
    let found = check("  return i.Text ?? i.Other || \"x\"");
    assert_eq!(codes(&found), ["MOV_EXPR_PARSE"], "{found:?}");
    assert!(found[0].message.contains("'??' and '||' cannot be mixed without parentheses"), "{}", found[0].message);
    let found = check("  return (i.Text ?? i.Other) || \"x\"");
    assert!(!codes(&found).contains(&"MOV_EXPR_PARSE"), "{found:?}");
}

#[test]
fn a_remedy_is_written_with_the_operator() {
    let found = check("  xs = [i]\n  return keyBy(xs, (x) => x.Text)");
    let key = found.iter().find(|d| d.code == "MOV_DICT_KEY_MAY_BE_ABSENT").unwrap_or_else(|| panic!("{found:?}"));
    assert!(key.message.contains("Give it a fallback: `… ?? \"none\"`") && !key.message.contains("coalesce"), "{}", key.message);
}
