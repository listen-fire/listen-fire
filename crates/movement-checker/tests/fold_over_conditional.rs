//! A list fold (retired `List.sum`, `List.avg`, `List.min`, `List.max`, or
//! the current `Number.sum`, `Number.average`, `Number.smallest`,
//! `Number.largest`) over a conditional, with or without a call of the
//! program's own inside it: the remedy a message prints is the conditional
//! as written, and checks clean put in the call's place. A conditional of
//! lists of numbers needs only the rename, which waits for `--all`.

use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const FOLDS: [(&str, &str); 4] = [("List.sum", "Number.sum"), ("List.avg", "Number.average"), ("List.min", "Number.smallest"), ("List.max", "Number.largest")];

fn check(body: &str) -> Vec<Diagnostic> {
    let source = format!("function parts(t: <text>) {{\n  return Text.split(t, \",\")\n}}\nfunction nums(t: <text>) {{\n  return [1, 2]\n}}\nfunction go(t: <text>, flag: <boolean>, xs: <number[]>, ys: <text[]>) {{\n{body}\n  return 1\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn errors(body: &str) -> Vec<Diagnostic> {
    check(body).into_iter().filter(|d| d.severity != Some(Severity::Info)).collect()
}

/// The code a message prints after its last em dash.
fn printed(d: &Diagnostic) -> &str {
    let (_, code) = d.message.rsplit_once(" — `").unwrap_or_else(|| panic!("no remedy printed: {}", d.message));
    code.strip_suffix('`').unwrap()
}

#[test]
fn a_remedy_over_a_conditional_of_text_lists_is_printed_and_checks_clean() {
    for conditional in ["flag ? ys : ys", "flag ? parts(t) : ys", "flag ? ys : parts(t)", "flag ? parts(t) : parts(t)"] {
        for (retired, current) in FOLDS {
            let converts = current != "Number.smallest" && current != "Number.largest";
            for call in [retired, current] {
                let found = errors(&format!("  s = {call}({conditional})"));
                let [d] = found.as_slice() else { panic!("{call}({conditional}): {found:#?}") };
                let remedy = printed(d);
                let converted = format!("map({conditional}, (x) => Number.parse(x))");
                let whole = match (converts, call == retired) {
                    (true, true) => {
                        assert_eq!(remedy, format!("{current}({converted})"), "{call}({conditional})");
                        remedy.to_string()
                    }
                    (true, false) => {
                        assert_eq!(remedy, converted, "{call}({conditional})");
                        format!("{current}({remedy})")
                    }
                    (false, true) => {
                        let sorted = if current == "Number.largest" { format!("{conditional}, {{ order: \"desc\" }}") } else { conditional.to_string() };
                        assert_eq!(remedy, format!("first(Text.sort({sorted}))"), "{call}({conditional})");
                        remedy.to_string()
                    }
                    (false, false) => {
                        assert_eq!(remedy, converted, "{call}({conditional})");
                        format!("{current}({remedy})")
                    }
                };
                let again = errors(&format!("  s = {whole}"));
                assert!(again.is_empty(), "{call}({conditional}) -> {whole}: {again:#?}");
            }
        }
    }
}

#[test]
fn a_conditional_of_number_lists_is_renamed_with_the_conditional_as_written() {
    for conditional in ["flag ? xs : xs", "flag ? nums(t) : xs", "flag ? xs : [1]"] {
        for (retired, current) in FOLDS {
            let body = format!("  s = {retired}({conditional})");
            let found = errors(&body);
            let [d] = found.as_slice() else { panic!("{body}: {found:#?}") };
            let fix = d.fix.as_ref().unwrap();
            assert_eq!(fix["safe"], serde_json::Value::Null, "{body}: waits for --all");
            let edits = fix["edits"].as_array().unwrap();
            assert_eq!(edits.len(), 1, "{body}");
            assert_eq!(edits[0]["text"], current, "{body}");
            assert!(errors(&format!("  s = {current}({conditional})")).is_empty(), "{current}({conditional})");
        }
    }
}
