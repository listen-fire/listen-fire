//! A piece checked inside its generated program, every place in the caller's text.

use movement_parser::ast::Loc;

use super::fixture;
use super::*;

fn at(kind: PieceKind, text: &str, origin: Loc) -> Piece<'_> {
    Piece { kind, text, origin, expected: None }
}

fn piece(kind: PieceKind, text: &str) -> Piece<'_> {
    at(kind, text, Loc { line: 1, col: 1 })
}

fn names(named: &[(&str, &str)]) -> FragmentScope {
    FragmentScope { names: named.iter().map(|(name, ty)| (name.to_string(), ty.to_string())).collect(), ..fixture::scope() }
}

fn only(checked: Result<FragmentCheck, FragmentRefusal>) -> FragmentDiagnostic {
    let checked = checked.unwrap();
    let [found] = <[FragmentDiagnostic; 1]>::try_from(checked.diagnostics.clone()).unwrap_or_else(|_| panic!("not one diagnostic: {:?}", checked.diagnostics));
    found
}

fn start(place: &FragmentPlace) -> Loc {
    match place {
        FragmentPlace::Piece(span) | FragmentPlace::Expected(span) | FragmentPlace::Companion(span) => span.start,
        FragmentPlace::Connection { span, .. } | FragmentPlace::Name { span, .. } => span.start,
        FragmentPlace::Wrapper => panic!("placed on the wrapper"),
    }
}

#[test]
fn a_clean_expression_has_its_type_and_no_note() {
    let checked = check_fragment(&piece(PieceKind::Expression, "n > 0"), &names(&[("n", "<number>")])).unwrap();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    assert_eq!(checked.result_type.as_deref(), Some("<boolean>"));
}

#[test]
fn a_companion_function_taking_a_record_has_no_note() {
    let mut scope = fixture::scope();
    scope.companion = Some("function settle(i: <billing-[:Invoice]->>) {\n  return i.Total\n}\n".into());
    let checked = check_fragment(&piece(PieceKind::Expression, "1"), &scope).unwrap();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn a_spelled_type_reads_back_as_an_expected_type() {
    let scope = names(&[("i", "<billing-[:Invoice]->>")]);
    for text in ["[1, 2]", "i", "i.Total ?? 0"] {
        let spelled = check_fragment(&piece(PieceKind::Expression, text), &scope).unwrap().result_type.unwrap();
        let again = check_fragment(&Piece { expected: Some(&spelled), ..piece(PieceKind::Expression, text) }, &scope).unwrap();
        assert!(again.diagnostics.is_empty(), "{text}: {spelled}: {:?}", again.diagnostics);
    }
}

// The checker places an unknown name at its whole expression, but an unknown
// function at its call: the column tests below call one to see where it is.
#[test]
fn a_record_is_spelled_as_a_parameter_of_its_connection_is_written() {
    let scope = names(&[("i", "<billing-[:Invoice]->>"), ("m", "<billing-[:Invoice]-> | null>")]);
    let spelled = |text: &str| check_fragment(&piece(PieceKind::Expression, text), &scope).unwrap().result_type;
    assert_eq!(spelled("i").as_deref(), Some("<billing-[:Invoice]->>"));
    let maybe = spelled("m").unwrap();
    assert_eq!(maybe, "<billing-[:Invoice]-> | null>");
    let again = check_fragment(&Piece { expected: Some(&maybe), ..piece(PieceKind::Expression, "m") }, &scope).unwrap();
    assert!(again.diagnostics.is_empty(), "{:?}", again.diagnostics);
}

#[test]
fn a_block_that_returns_nothing_has_no_type() {
    assert_eq!(check_fragment(&piece(PieceKind::Block, "x = 1"), &fixture::scope()).unwrap().result_type, None);
}

#[test]
fn an_error_on_the_first_line_is_placed_with_the_origin_column() {
    let d = only(check_fragment(&at(PieceKind::Expression, "n > nope(1)", Loc { line: 7, col: 13 }), &names(&[("n", "<number>")])));
    assert_eq!(d.code, "MOV_FUNCTION_UNKNOWN");
    assert_eq!(start(&d.place), Loc { line: 7, col: 17 });
}

#[test]
fn an_error_on_a_later_block_line_keeps_its_column() {
    let d = only(check_fragment(&at(PieceKind::Block, "x = 1\ny = nope\nreturn y", Loc { line: 7, col: 13 }), &fixture::scope()));
    assert_eq!(start(&d.place), Loc { line: 8, col: 5 });
}

#[test]
fn columns_after_an_emoji_count_utf16_units() {
    let d = only(check_fragment(&piece(PieceKind::Expression, "\"😀\" == nope(1)"), &fixture::scope()));
    assert_eq!(start(&d.place), Loc { line: 1, col: 9 });
}

#[test]
fn a_column_after_u_fdd0_is_the_written_column() {
    let d = only(check_fragment(&piece(PieceKind::Expression, "\"\u{FDD0}\" == nope(1)"), &fixture::scope()));
    assert_eq!(start(&d.place), Loc { line: 1, col: 8 });
}

#[test]
fn a_fix_is_placed_in_the_piece() {
    let d = only(check_fragment(&piece(PieceKind::Expression, "i.Total"), &names(&[("i", "<billing-[:Invoice]-> | null>")])));
    assert_eq!(d.code, "MOV_ABSENT_REQUIRED");
    let fix = d.fix.expect("the `?.` fix");
    assert!(matches!(fix.edits[0].place, FragmentPlace::Piece(span) if span.start == Loc { line: 1, col: 2 }), "{fix:?}");
}

#[test]
fn diagnostics_in_a_name_a_connection_and_the_companion_are_placed_there() {
    let mut scope = names(&[("i", "<billing-[:Nope]->>")]);
    scope.connections.push(("crm".into(), "connect `@lf/nope`".into()));
    scope.companion = Some("function f() {\n  return nope\n}\n".into());
    let checked = check_fragment(&piece(PieceKind::Expression, "1"), &scope).unwrap();
    assert!(checked.diagnostics.iter().any(|d| matches!(d.place, FragmentPlace::Name { index: 0, .. })), "{:?}", checked.diagnostics);
    assert!(checked.diagnostics.iter().any(|d| matches!(d.place, FragmentPlace::Connection { index: 1, .. }) && d.code == "MOV_NAME_UNRESOLVED"), "{:?}", checked.diagnostics);
    assert!(checked.diagnostics.iter().any(|d| matches!(d.place, FragmentPlace::Companion(span) if span.start.line == 2)), "{:?}", checked.diagnostics);
}

#[test]
fn an_expected_type_mismatch_is_the_checkers_error_at_the_piece() {
    let d = only(check_fragment(&Piece { expected: Some("<boolean>"), ..piece(PieceKind::Expression, "n + 1") }, &names(&[("n", "<number>")])));
    assert_eq!(d.code, "MOV_RETURN_TYPE");
    assert!(matches!(d.place, FragmentPlace::Piece(_)), "{d:?}");
}

#[test]
fn a_type_declaration_in_a_block_keeps_its_code() {
    let d = only(check_fragment(&piece(PieceKind::Block, "type T = <number>\nreturn 1"), &fixture::scope()));
    assert_eq!(d.code, "MOV_TYPE_NOT_AT_FILE_LEVEL");
}

#[test]
fn a_companion_using_the_wrapper_name_is_refused() {
    let mut scope = fixture::scope();
    scope.companion = Some("function lf_fragment() {\n  return 1\n}\n".into());
    assert!(matches!(
        check_fragment(&piece(PieceKind::Expression, "1"), &scope),
        Err(FragmentRefusal::WrapperNameTaken { place: FragmentPlace::Companion(_) })
    ));
}

#[test]
fn a_name_using_the_wrapper_name_is_refused() {
    let scope = names(&[("lf_fragment", "<number>")]);
    assert!(matches!(
        check_fragment(&piece(PieceKind::Expression, "1"), &scope),
        Err(FragmentRefusal::WrapperNameTaken { place: FragmentPlace::Name { index: 0, .. } })
    ));
}

#[test]
fn a_pin_this_release_does_not_read_is_refused() {
    let scope = FragmentScope { language_version: "0.1.0".into(), ..fixture::scope() };
    assert!(matches!(check_fragment(&piece(PieceKind::Expression, "1"), &scope), Err(FragmentRefusal::LanguageVersion(_))));
}

#[test]
fn effects_say_what_the_piece_reads_writes_waits_on_and_fires() {
    let mut scope = names(&[("i", "<billing-[:Invoice]->>")]);
    scope.companion = Some("function notify(x: <billing-[:Invoice]->>) {\n  return 1\n}\n".into());
    let effects = |text: &str| check_fragment(&piece(PieceKind::Block, text), &scope).unwrap().effects.unwrap();
    assert_eq!(effects("return count(i-[:Documents]->) > 0").reads, ["billing"]);
    assert_eq!(effects("write i { Status: \"sent\" }").writes, ["billing"]);
    assert!(effects("await sleep(1h)").suspends);
    assert!(effects("fire notify(i)").fires);
    let quiet = effects("return 1");
    assert!(quiet.reads.is_empty() && quiet.writes.is_empty() && !quiet.suspends && !quiet.fires && !quiet.ai && !quiet.now);
}

#[test]
fn a_fire_in_a_companion_function_the_piece_calls_fires() {
    let mut scope = names(&[("i", "<billing-[:Invoice]->>")]);
    scope.companion = Some("function notify(x: <billing-[:Invoice]->>) {\n  return 1\n}\nfunction tell(x: <billing-[:Invoice]->>) {\n  fire notify(x)\n}\n".into());
    let effects = check_fragment(&piece(PieceKind::Block, "tell(i)"), &scope).unwrap().effects.unwrap();
    assert!(effects.fires);
}

#[test]
fn a_piece_ending_in_a_comment_checks_clean() {
    assert!(check_fragment(&piece(PieceKind::Expression, "1 # one"), &fixture::scope()).unwrap().diagnostics.is_empty());
}

#[test]
fn an_empty_expression_is_refused_at_its_origin() {
    let d = only(check_fragment(&at(PieceKind::Expression, "", Loc { line: 4, col: 9 }), &fixture::scope()));
    assert_eq!(d.code, "MOV_EXPR_PARSE"); // the statement parses; its expression is the checker's to read
    assert!(matches!(d.place, FragmentPlace::Piece(span) if span.start == Loc { line: 4, col: 9 }), "{d:?}");
}

#[test]
fn a_connect_line_and_a_type_each_check_in_place() {
    assert!(check_fragment(&piece(PieceKind::Connect, "connect `@acme/billing` using acme_billing"), &fixture::scope()).unwrap().diagnostics.is_empty());
    assert!(matches!(only(check_fragment(&piece(PieceKind::Type, "<billing-[:Nope]->>"), &fixture::scope())).place, FragmentPlace::Piece(_)));
}

#[test]
fn the_program_text_is_the_connections_and_the_companion() {
    let mut scope = fixture::scope();
    scope.companion = Some("function f() {\n  return 1\n}".into());
    assert_eq!(scope.program_text(), "billing = connect `@acme/billing` using acme_billing\nfunction f() {\n  return 1\n}\n");
}
