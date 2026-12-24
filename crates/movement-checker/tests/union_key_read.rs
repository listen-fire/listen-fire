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
    // `?.` forgives the absence it is written after, not one further on: `x.a` may be absent for its own reason.
    let deeper = "  x = n > 1 ? { a: n > 2 ? { b: 1 } : null } : null\n";
    let told = one(errors(&format!("{deeper}  y = x?.a.b")), "MOV_ABSENT_REQUIRED");
    assert!(told.contains("'x.a' may be absent"), "{told}");
    assert_eq!(errors(&format!("{deeper}  y: <number> = x?.a?.b ?? 0")), Vec::<String>::new());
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

/// A check on a key path (`x.b != null`, `x.a.b == null`) narrows the name
/// it starts at along that path, through the one narrowing a check on a
/// name uses, so every form that narrows a name narrows such a path: the
/// branch, the else branch, an early return, `&&`, a conditional. Off a
/// union, a member that lacks a key along the path is no longer what the
/// name holds, since a read off it would be absent (TypeScript's `in`).
#[test]
fn a_check_on_a_key_path_narrows_the_read_of_that_path() {
    let single = "function g(n: <number>, r: <{ a: number, b?: number }>, s: <{ a: { b?: number } }>): <number> {\n";
    let narrowed = |head: &str, path: &str| {
        vec![
            format!("{head}  if ({path} != null) {{\n    y: <number> = {path}\n  }}"),
            format!("{head}  if ({path} == null) {{\n    return 0\n  }}\n  y: <number> = {path}"),
            format!("{head}  if ({path} == null) {{\n    return 0\n  }} else {{\n    y: <number> = {path}\n  }}"),
            format!("{head}  if ({path} != null && {path} > 1) {{\n    y: <number> = {path}\n  }}"),
            format!("{head}  y: <number> = {path} != null ? {path} : 0"),
        ]
    };
    let unnarrowed = |head: &str, path: &str| {
        vec![
            format!("{head}  y: <number> = {path}"),
            format!("{head}  if ({path} == null) {{\n    y: <number> = {path}\n  }}"),
            format!("{head}  if ({path} != null) {{\n    z = 1\n  }}\n  y: <number> = {path}"),
        ]
    };
    let mut cases = vec![(TWO.to_string(), "x.b"), (THREE.to_string(), "x.b"), ("  x = { a: 1, b: n > 1 ? 2 : null }\n".to_string(), "x.b")];
    cases.push(("  x = n > 1 ? { a: { b: 1 } } : { a: { c: 1 } }\n".to_string(), "x.a.b"));
    cases.push(("  x = { a: { b: n > 1 ? 2 : null } }\n".to_string(), "x.a.b"));
    for (head, path) in &cases {
        for body in narrowed(head, path) {
            assert_eq!(errors(&body), Vec::<String>::new(), "{body}");
        }
        for body in unnarrowed(head, path) {
            let told = one(errors(&body), "MOV_BINDING_TYPE");
            assert!(told.contains("may be absent"), "{body}\n{told}");
        }
    }
    // `r.b`, one key off one record, was narrowed before paths were: it guards that narrowing; `s.a.b` is the path.
    for (head, path) in [(single, "r.b"), (single, "s.a.b")] {
        for body in narrowed("", path) {
            assert_eq!(declared(head, &body), Vec::<String>::new(), "{body}");
        }
        for body in unnarrowed("", path) {
            let told = one(declared(head, &body), "MOV_BINDING_TYPE");
            assert!(told.contains("may be absent"), "{body}\n{told}");
        }
    }
    // The member the check rules out is gone: a key only it had is no longer one the name may hold.
    let told = one(errors("  x = n > 1 ? { a: 1, c: 3 } : { a: 1, b: 2 }\n  if (x.b != null) {\n    y = x.c\n  }"), "MOV_DICT_UNKNOWN_KEY");
    assert!(told.contains("no key \"c\""), "{told}");
    // A wait between the check and the read keeps the narrowing, as it keeps a name's: a value never changes.
    for head in ["  x = n > 1 ? { b: 1 } : null\n  if (x != null) {\n", "  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n  if (x.b != null) {\n"] {
        assert_eq!(errors(&format!("{head}    await sleep(1d)\n    y: <number> = x.b\n  }}")), Vec::<String>::new(), "{head}");
    }
    // A binding never changes, so nothing can be assigned between the check and the read.
    let told = errors(&format!("{TWO}  if (x.b != null) {{\n    x = {{ a: 1 }}\n  }}"));
    assert!(told.iter().any(|d| d.starts_with("MOV_REBOUND_NAME")), "{told:?}");
}

/// `errors`, for a body under a function `head` that declares its own parameters.
fn declared(head: &str, body: &str) -> Vec<String> {
    let source = format!("{head}{body}\n  return 1\n}}\n");
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    sides::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

/// A key read off a union of a record and a list of records is read off
/// each member: the list answers as a read off a list does, a list of the
/// key's values, so the read is the union of the two.
#[test]
fn a_key_read_off_a_union_of_a_record_and_a_list_of_records_reads_each_member() {
    let mixed = "  x = n > 1 ? { a: 1 } : [{ a: 1 }]\n";
    for read in ["x.a", "(n > 1 ? { a: 1 } : [{ a: 1 }]).a"] {
        let told = one(errors(&format!("{mixed}  y: <number> = {read}")), "MOV_BINDING_TYPE");
        assert!(told.ends_with("but this is number | number[]"), "{read}: {told}");
    }
    let told = one(errors("  x = n > 1 ? { a: \"t\" } : [{ a: 1 }]\n  y: <text> = x.a"), "MOV_BINDING_TYPE");
    assert!(told.ends_with("but this is number[] | text"), "{told}");
    let told = one(errors(&format!("{mixed}  y = x.z")), "MOV_DICT_UNKNOWN_KEY");
    assert!(told.contains("no key \"z\""), "{told}");
}

/// Every other form a check on a key path takes, beside those above: a
/// negated check and `||` narrow as for a name; the true branch of
/// `== null` keeps every member; a read through an index or a call's answer
/// is not a name, so nothing is narrowed (each call answers anew), but
/// for an entry at a written index (`xs[0]`); a check
/// through a holder that may be absent proves the holder present too, as
/// TypeScript narrows `x?.b`; a closure reads the name as narrowed, since a
/// binding never changes; `x["b"]` is the read `x.b`.
#[test]
fn every_form_of_a_check_on_a_key_path_narrows_as_a_check_on_a_name() {
    for body in [
        format!("{TWO}  if (!(x.b == null)) {{\n    y: <number> = x.b\n  }}"),
        format!("{TWO}  y: <number> = !(x.b == null) ? x.b : 0"),
        format!("{TWO}  if (x.b == null || n > 1) {{\n    z = 1\n  }} else {{\n    y: <number> = x.b\n  }}"),
        format!("{TWO}  if (x.b == null || n > 1) {{\n    return 0\n  }}\n  y: <number> = x.b"),
        format!("{TWO}  if (x.b != null) {{\n    y: <number[]> = map([1], (v) => x.b)\n  }}"),
        format!("{TWO}  y: <number[]> = x.b != null ? map([1], (v) => x.b) : []"),
        format!("{TWO}  if (x[\"b\"] != null) {{\n    y: <number> = x[\"b\"]\n  }}"),
        format!("{TWO}  if (x.b != null) {{\n    y: <number> = x[\"b\"]\n  }}"),
    ] {
        assert_eq!(errors(&body), Vec::<String>::new(), "{body}");
    }
    let listed = "  xs = map([1, 2], (v) => n > v ? { a: 1 } : { a: 1, b: 2 })\n";
    let answers = "function h(n: <number>) {\n  return n > 1 ? { a: 1 } : { a: 1, b: 2 }\n}\n";
    let mut unnarrowed = vec![
        format!("{TWO}  if (x.b == null || n > 1) {{\n    y: <number> = x.b\n  }}"),
        format!("  x = n > 1 ? {{ a: 1, c: 3 }} : {{ a: 1, b: 2 }}\n  if (x.b == null) {{\n    y: <number> = x.c\n  }}"),
        format!("{listed}  if (xs[n]?.b != null) {{\n    y: <number> = xs[n]?.b\n  }}"),
        "  x = { items: map([1, 2], (v) => n > v ? { a: 1 } : { a: 1, b: 2 }) }\n  if (x.items[0]?.b != null) {\n    y: <number> = x.items[0]?.b\n  }".to_string(),
        format!("{TWO}  y: <number> = x[\"b\"]"),
    ]
    .into_iter()
    .map(|body| errors(&body))
    .collect::<Vec<_>>();
    unnarrowed.push(answered(answers, "  if (h(n).b != null) {\n    y: <number> = h(n).b\n  }"));
    for told in unnarrowed {
        let told = one(told, "MOV_BINDING_TYPE");
        assert!(told.contains("may answer nothing") || told.contains("may be absent"), "{told}");
    }
    // The true branch of `== null` keeps the member that lacks the key, so a key only it has is still one the name may hold.
    assert_eq!(errors("  x = n > 1 ? { a: 1, c: 3 } : { a: 1, b: 2 }\n  if (x.b == null) {\n    y = x.c\n  }"), Vec::<String>::new());
    let told = one(errors(&format!("{TWO}  if (x[\"b\"] != null) {{\n    y: <text> = x[\"b\"]\n  }}")), "MOV_BINDING_TYPE");
    assert!(told.ends_with("but this is number"), "{told}");
    // A holder that may be absent.
    let maybe = "  x = n > 1 ? { a: 1, b: n > 2 ? 2 : null } : null\n";
    for body in [
        format!("{maybe}  if (x?.b != null) {{\n    y: <number> = x?.b\n  }}"),
        format!("{maybe}  if (x?.b != null) {{\n    y: <number> = x.b\n  }}"),
        format!("{maybe}  if (x?.b == null) {{\n    return 0\n  }}\n  y: <number> = x.b"),
    ] {
        assert_eq!(errors(&body), Vec::<String>::new(), "{body}");
    }
    // An entry at a written index is narrowed as a name is, as TypeScript narrows `xs[0]`, whatever its index may miss.
    assert_eq!(errors(&format!("{listed}  if (xs[0]?.b != null) {{\n    y: <number> = xs[0]?.b\n  }}")), Vec::<String>::new());
    let told = one(errors(&format!("{maybe}  if (x?.b == null) {{\n    y: <number> = x?.a\n  }}")), "MOV_BINDING_TYPE");
    assert!(told.contains("may be absent"), "{told}");
    // `.` through it is still refused where it is written, and only there.
    let told = one(errors(&format!("{maybe}  if (x.b != null) {{\n    y: <number> = x.b\n  }}")), "MOV_ABSENT_REQUIRED");
    assert!(!told.contains("lines"), "{told}");
    // A lambda's parameter cannot reuse the narrowed name, so it never reads the narrowing.
    one(errors(&format!("{TWO}{listed}  y = x.b != null ? map(xs, (x) => x.b) : []")), "MOV_SHADOWED_NAME");
    // A union with a member that has no fields: the check and the read are each refused, where each is written.
    let told = errors("  x = n > 1 ? { b: 1 } : 5\n  if (x.b != null) {\n    y: <number> = x.b\n  }");
    assert!(told.len() == 2 && told.iter().all(|d| d.starts_with("MOV_TEXT_HAS_NO_FIELDS")), "{told:?}");
}

/// A key read off a plain list of records is a list of the key's values,
/// read off each member as off a union of records, as the run reads it.
#[test]
fn a_key_read_off_a_plain_list_of_records_is_a_list_of_the_keys_values() {
    let mut wrong = Vec::new();
    for (list, read, said) in [
        ("  xs = [{ b: 1 }]\n", "xs.b", "but this is number[]"),
        ("  xs = [{ b: 1 }, { b: 2 }]\n", "xs.b", "but this is number[]"),
        ("  xs = map([1], (v) => ({ b: v }))\n", "xs.b", "but this is number[]"),
        ("  xs = [{ a: 1 }, { a: 1, b: 2 }]\n", "xs.b", "but this is (number | null)[]"),
        ("  xs = [{ b: { c: 1 } }]\n", "xs.b", "but this is { c: number }[]"),
        ("", "([{ b: 1 }]).b", "but this is number[]"),
        ("  h = (k: <number>) => [{ b: k }]\n", "h(n).b", "but this is number[]"),
    ] {
        let told = errors(&format!("{list}  y: <text> = {read}"));
        if !(told.len() == 1 && told[0].starts_with("MOV_BINDING_TYPE") && told[0].ends_with(said)) {
            wrong.push(format!("{list}{read}: {told:?}"));
        }
    }
    let told = errors("  xs = [{ a: 1 }]\n  y = xs.z");
    if !(told.len() == 1 && told[0].starts_with("MOV_DICT_UNKNOWN_KEY")) {
        wrong.push(format!("xs.z: {told:?}"));
    }
    let told = errors("  xs = [{ b: 1 }]\n  y: <number[]> = xs.b");
    if !told.is_empty() {
        wrong.push(format!("number[]: {told:?}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
