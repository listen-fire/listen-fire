//! A key read off a union of record values is read off each member, as
//! TypeScript reads it: a key every member has is the union of its types; a
//! key some member lacks may be absent (that member contributes absence), as
//! a key read off a record whose keys are not all known may be; a key no
//! member has is refused as it is for one record. Absence is narrowed the
//! ordinary way (a check for it, `??`).

#[path = "support/sides.rs"]
mod sides;

use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

fn errors(body: &str) -> Vec<String> {
    let source = format!("function g(n: <number>): <number> {{\n{body}\n  return 1\n}}\n");
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    sides::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

fn one(told: Vec<String>, code: &str) -> String {
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with(code), "{told:?}");
    told.into_iter().next().unwrap_or_default()
}

const TWO: &str = "  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n";
const THREE: &str = "  x = n > 1 ? { a: 1 } : n > 2 ? { a: 1, b: 2 } : { a: 3, b: 4, c: \"t\" }\n";
/// A list of records of differing keys, whose members' types share no one type, holds their union.
const LISTED: &str = "  xs = [{ a: 1 }, { a: 1, b: 2 }, { a: 3, c: \"t\" }]\n";

#[test]
fn a_key_a_member_lacks_may_be_absent() {
    for union in [TWO, THREE] {
        let told = one(errors(&format!("{union}  y: <number> = x.b")), "MOV_BINDING_TYPE");
        assert!(told.contains("may be absent"), "{told}");
    }
    let told = one(errors(&format!("{LISTED}  y: <number[]> = map(xs, (x) => x.b)")), "MOV_BINDING_TYPE");
    assert!(told.contains("may be absent"), "{told}");
}

#[test]
fn a_key_every_member_has_reads_as_the_union_of_its_types() {
    for union in [TWO, THREE] {
        assert_eq!(errors(&format!("{union}  y: <number> = x.a")), Vec::<String>::new(), "{union}");
    }
    assert_eq!(errors(&format!("{LISTED}  y: <number[]> = map(xs, (x) => x.a)")), Vec::<String>::new());
    let told = one(errors("  x = n > 1 ? { a: 1 } : { a: \"t\" }\n  y: <number> = x.a"), "MOV_BINDING_TYPE");
    assert!(told.ends_with("but this is number | text"), "{told}");
}

#[test]
fn a_key_no_member_has_is_refused_as_for_one_record() {
    let alone = one(errors("  x = { a: 1 }\n  y = x.z"), "MOV_");
    let code = alone.split(' ').next().unwrap_or_default().to_string();
    for union in [TWO, THREE] {
        one(errors(&format!("{union}  y = x.z")), &code);
    }
    one(errors(&format!("{LISTED}  y = map(xs, (x) => x.z)")), &code);
}

#[test]
fn absence_of_a_key_a_member_lacks_narrows_the_ordinary_way() {
    for union in [TWO, THREE] {
        assert_eq!(errors(&format!("{union}  y: <number> = x.b ?? 0")), Vec::<String>::new(), "{union}");
        assert_eq!(errors(&format!("{LISTED}  y: <number[]> = map(xs, (x) => x.b ?? 0)")), Vec::<String>::new());
        assert_eq!(errors(&format!("{union}  b = x.b\n  if (b == null) {{\n    return 0\n  }}\n  y: <number> = b")), Vec::<String>::new(), "{union}");
    }
}


/// A list of two record values of differing keys holds their union too, so
/// a key one lacks may be absent, as it was when the list was a map of
/// their values.
#[test]
fn a_key_read_off_a_list_of_two_shapes_may_be_absent() {
    let two = "  xs = [{ a: 1 }, { a: 1, b: 2 }]\n";
    let told = one(errors(&format!("{two}  y: <number[]> = map(xs, (x) => x.b)")), "MOV_BINDING_TYPE");
    assert!(told.contains("may be absent"), "{told}");
    assert_eq!(errors(&format!("{two}  y: <number[]> = map(xs, (x) => x.a)")), Vec::<String>::new());
}


/// `e?.k` is the read's type, or absent whenever `e` may be absent, as
/// TypeScript types it, whatever `e` is: a name, a read, a call's answer, a
/// list's member. A chain short circuits whole (`x?.a.b`). The result is
/// then narrowed the ordinary way.
#[test]
fn a_read_with_question_dot_off_a_value_that_may_be_absent_may_be_absent() {
    let maybe_a = "  x = n > 1 ? { a: { b: 1 } } : { c: 2 }\n";
    let maybe_x = "  x = n > 1 ? { b: 1 } : null\n";
    let maybe_xa = "  x = n > 1 ? { a: { b: 1 } } : null\n";
    let answers = "function h(n: <number>) {\n  return n > 1 ? { b: 1 } : null\n}\n";
    for body in [
        format!("{maybe_a}  y: <number> = x.a?.b"),
        format!("{maybe_x}  y: <number> = x?.b"),
        format!("{maybe_xa}  y: <number> = x?.a?.b"),
        format!("{maybe_xa}  y: <number> = x?.a.b"),
        "  xs = [{ a: 1 }, null, { a: 2, b: 3 }]\n  y: <number[]> = map(xs, (x) => x?.a)".to_string(),
        "  xs = [{ b: 1 }, null]\n  y: <number> = xs[n]?.b".to_string(),
    ] {
        let told = one(errors(&body), "MOV_BINDING_TYPE");
        assert!(told.contains("may be absent"), "{body}\n{told}");
    }
    let told = one(answered(answers, "  y: <number> = h(n)?.b"), "MOV_BINDING_TYPE");
    assert!(told.contains("may be absent"), "{told}");
    for body in [
        format!("{maybe_a}  y: <number> = x.a?.b ?? 0"),
        format!("{maybe_x}  y: <number> = x?.b ?? 0"),
        format!("{maybe_xa}  y: <number> = x?.a?.b ?? 0"),
        format!("{maybe_xa}  y: <number> = x?.a.b ?? 0"),
        format!("{maybe_x}  b = x?.b\n  if (b == null) {{\n    return 0\n  }}\n  y: <number> = b"),
        format!("{maybe_x}  y: <number | null> = x?.b"),
    ] {
        assert_eq!(errors(&body), Vec::<String>::new(), "{body}");
    }
    assert_eq!(answered(answers, "  y: <number> = h(n)?.b ?? 0"), Vec::<String>::new());
}

/// A key read off a call's answer is read as off a name holding it.
#[test]
fn a_key_read_off_a_call_answering_a_union_of_records_reads_as_off_a_name() {
    let answers = "function h(n: <number>) {\n  return n > 1 ? { a: 1 } : { a: 1, b: 2 }\n}\n";
    assert_eq!(answered(answers, "  y: <number> = h(n).a"), Vec::<String>::new());
    assert_eq!(errors("  y: <number> = (n > 1 ? { a: 1 } : { a: 1, b: 2 }).a"), Vec::<String>::new());
    let off_name = one(answered(answers, "  r = h(n)\n  y: <number> = r.b"), "MOV_BINDING_TYPE");
    let off_answer = one(answered(answers, "  y: <number> = h(n).b"), "MOV_BINDING_TYPE");
    assert!(off_name.contains("may be absent") && off_answer.contains("may be absent"), "{off_name}\n{off_answer}");
}

/// A list of records of differing keys that is not written in place, a
/// list operation's answer or a list spread into another, holds their
/// union too: a key no member has is refused as off the list written in
/// place.
#[test]
fn a_list_not_written_in_place_holds_the_union_of_its_records() {
    let code = one(errors(&format!("{LISTED}  y = map(xs, (x) => x.z)")), "MOV_").split(' ').next().unwrap_or_default().to_string();
    for made in ["  xs = map([1, 2], (v) => n > v ? { a: 1 } : { b: 2 })\n", "  ys = [{ a: 1 }]\n  xs = [...ys, { b: 2 }]\n"] {
        one(errors(&format!("{made}  y = map(xs, (x) => x.z)")), &code);
    }
}

/// `errors`, with `functions` declared before the function the body is in.
fn answered(functions: &str, body: &str) -> Vec<String> {
    let source = format!("{functions}function g(n: <number>): <number> {{\n{body}\n  return 1\n}}\n");
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    sides::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

/// A key read off a union one of whose members is not a record is refused
/// for that member, in the words a read off that value alone gets, as
/// TypeScript refuses it (the key is not on `number`). `?.` forgives
/// absence, not a member that has no fields. The read goes on as off the
/// records, so the one mistake is said once.
#[test]
fn a_key_read_off_a_union_with_a_member_that_is_not_a_record_is_refused() {
    let alone = one(errors("  m = 5\n  y = m.a"), "MOV_TEXT_HAS_NO_FIELDS");
    assert!(alone.contains("'m' is a number, and a number has no fields — 'a' is not something it holds"), "{alone}");
    for (member, said) in [("5", "a number"), ("\"t\"", "text"), ("true", "a true/false value"), ("[1]", "a list of numbers")] {
        for read in ["x.a", "x?.a"] {
            let told = one(errors(&format!("  x = n > 1 ? {{ a: 1 }} : {member}\n  y: <number> = {read}")), "MOV_TEXT_HAS_NO_FIELDS");
            assert!(told.starts_with(&format!("MOV_TEXT_HAS_NO_FIELDS 'x' may be {said}, and ")), "{read} off {member}: {told}");
        }
    }
    let listed = "  xs = [{ a: 1 }, 5]\n";
    // `xs[n]` may be absent too, so the read off it is written with `?.`.
    for read in ["map(xs, (x) => x.a)", "xs[n]?.a"] {
        one(errors(&format!("{listed}  y = {read}")), "MOV_TEXT_HAS_NO_FIELDS");
    }
    one(errors("  x = n > 1 ? { a: { b: 1 } } : { a: 5 }\n  y = x.a.b"), "MOV_TEXT_HAS_NO_FIELDS");
    one(errors("  y = (n > 1 ? { a: 1 } : 5).a"), "MOV_TEXT_HAS_NO_FIELDS");
    // A union of records alone reads as it did; a member whose type is not known (json) leaves the value json, read untyped.
    assert_eq!(errors("  x = n > 1 ? { a: 1 } : { a: 2, b: 3 }\n  y: <number> = x.a"), Vec::<String>::new());
    let source = "function g(n: <number>, j: <json>): <number> {\n  x = n > 1 ? { a: 1 } : j\n  y: <text> = x.a\n  return 1\n}\n";
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    assert_eq!(sides::check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).count(), 0);
}
