//! A module may declare that it cuts a walk of an edge at its own ceiling
//! (`ceiling`). From 0.18 a walk it cut fails when the program stated no
//! limit, so the check warns a hop over that edge with no LIMIT within the
//! ceiling (`MOV_WALK_CEILING`), and one with an ORDER BY the module does
//! not apply itself, whatever its LIMIT. One system, `mail`: `Messages` has
//! a ceiling of 100, newest first by a number; `Dated` a ceiling of 50,
//! oldest first by a date; `Plain` declares none.

use movement_checker::{CheckOptions, Diagnostic, Severity};
use movement_parser::catalog::types::CatalogSnapshot;

const CODE: &str = "MOV_WALK_CEILING";

fn catalog() -> CatalogSnapshot {
    let snapshot = r#"{"adapters":{
  "mail":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Message":{"properties":{"Id":"text","Date":"number"},"edges":{}},
    "Letter":{"properties":{"Id":"text","Sent":"date"},"edges":{}}},
    "collections":{
      "Messages":{"target":"Message","capability":{"filter":"bounded","order":"bounded","supportsLimit":true,"ceiling":100,"naturalOrder":{"field":"Date","direction":"desc"}}},
      "Dated":{"target":"Letter","capability":{"filter":"bounded","order":"bounded","supportsLimit":true,"ceiling":50,"naturalOrder":{"field":"Sent","direction":"asc"}}},
      "Plain":{"target":"Message","capability":{"filter":"bounded","supportsLimit":true,"naturalOrder":{"field":"Date","direction":"desc"}}}},
    "writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;
    CatalogSnapshot::load(snapshot).unwrap_or_else(|e| panic!("{snapshot}: {e:?}"))
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn ceiling_warnings(body: &str) -> Vec<(Option<Severity>, String)> {
    let source = format!("import {{ mail as mail_module }} from adapters; mail = connect mail_module; function reads() {{\n{body}  return 1\n}}\n");
    let found: Vec<Diagnostic> = movement_checker::check_source(&source, &catalog(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found.into_iter().filter(|d| d.code == CODE).map(|d| (d.severity, d.message)).collect()
}

#[test]
fn walk_ceiling_warns_a_hop_with_no_limit() {
    let expected = "Every run reads at most 100 records of 'Messages', the module's own ceiling; with no LIMIT the run fails when there are more. Add a LIMIT of 100 or less, or narrow the WHERE.";
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages]->\n"), [(Some(Severity::Warning), expected.to_string())]);
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages WHERE m.Id == \"a\"]->\n").len(), 1);
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages LIMIT 101]->\n").len(), 1);
}

#[test]
fn walk_ceiling_is_quiet_with_a_limit_within_it() {
    assert!(ceiling_warnings("  xs = mail-[m:Messages LIMIT 100]->\n").is_empty());
    assert!(ceiling_warnings("  xs = mail-[m:Messages LIMIT 5]->\n").is_empty());
    assert!(ceiling_warnings("  xs = mail-[m:Plain]->\n").is_empty());
}

/// A walk in the edge's declared natural order, field and direction, is in
/// the order the module applies itself: within the ceiling it is quiet,
/// whatever the field's type.
#[test]
fn walk_ceiling_is_quiet_in_the_modules_own_order_within_it() {
    assert!(ceiling_warnings("  xs = mail-[m:Messages ORDER BY m.Date DESC LIMIT 20]->\n").is_empty());
    assert!(ceiling_warnings("  xs = mail-[m:Messages ORDER BY m.Date DESC LIMIT 100]->\n").is_empty());
    assert!(ceiling_warnings("  xs = mail-[m:Dated ORDER BY m.Sent LIMIT 10]->\n").is_empty());
    assert!(ceiling_warnings("  xs = mail-[m:Dated ORDER BY m.Sent ASC LIMIT 50]->\n").is_empty());
}

/// An ORDER BY the module does not apply, within the ceiling: the engine
/// cannot sort past the records the module cut, so the run fails when there
/// are more.
#[test]
fn walk_ceiling_warns_an_order_the_module_does_not_apply_whatever_the_limit() {
    let within = "Every run reads at most 100 records of 'Messages', the module's own ceiling; when there are more the run fails. The module returns them in its own order, so the engine cannot sort past them: order by the edge's own order or narrow the WHERE.";
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages ORDER BY m.Id LIMIT 20]->\n"), [(Some(Severity::Warning), within.to_string())]);
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages ORDER BY m.Date LIMIT 20]->\n").len(), 1);
    assert_eq!(ceiling_warnings("  xs = mail-[m:Dated ORDER BY m.Sent DESC LIMIT 10]->\n").len(), 1);
    let unlimited = "Every run reads at most 100 records of 'Messages', the module's own ceiling; with no LIMIT the run fails when there are more. Add a LIMIT of 100 or less, or narrow the WHERE. The module returns them in its own order, so the engine cannot sort past them: order by the edge's own order or narrow the WHERE.";
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages ORDER BY m.Id]->\n"), [(Some(Severity::Warning), unlimited.to_string())]);
    assert!(ceiling_warnings("  xs = mail-[m:Plain ORDER BY m.Id LIMIT 5]->\n").is_empty());
}

/// The checker reads its own release's language, and a host refuses a pin of
/// another compatibility key before asking it anything: an older pin is
/// told to upgrade, so it is never shown a warning only 0.18 raises.
#[test]
fn walk_ceiling_is_only_emitted_under_a_0_18_pin() {
    assert!(movement_checker::language_version_diagnostic("0.17.2").is_some());
    assert!(movement_checker::language_version_diagnostic(movement_parser::version::LANGUAGE_VERSION).is_none());
    assert_eq!(ceiling_warnings("  xs = mail-[m:Messages]->\n").len(), 1);
}
