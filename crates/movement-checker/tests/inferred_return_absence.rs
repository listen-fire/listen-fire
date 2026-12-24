//! A function or closure with no declared return answers the join of all
//! its `return`s, as `c ? a : b` answers (0.17): a written `null`, a
//! returned value that may be absent, or a body that can reach its end
//! while another path returns a value makes the answer one that may be
//! absent, whatever the order of the returns. The destinations then refuse
//! it by themselves, as they refuse `only(…)`.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// `Company`: a name and a `Stage`.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

/// One plane: the type, a list of it, a value of it that may be absent, a
/// use that needs it present and the same use where it may be absent.
struct Plane {
    name: &'static str,
    ty: &'static str,
    list: &'static str,
    maybe: &'static str,
    /// A list of it, as an expression.
    items: &'static str,
    needs_present: &'static str,
    allows_absent: &'static str,
}

const PLANES: [Plane; 3] = [
    Plane { name: "record", ty: "c-[:Companies]->", list: "number[]", maybe: "only(c-[:Companies]->)", items: "List.from(c-[:Companies]->)", needs_present: "  r = {}.Name", allows_absent: "  r = {}?.Name" },
    Plane { name: "number", ty: "number", list: "number[]", maybe: "only(xs)", items: "xs", needs_present: "  r = {} + 1", allows_absent: "  r = ({} ?? 0) + 1" },
    Plane { name: "option", ty: "S", list: "S[]", maybe: "only(xs)", items: "xs", needs_present: "  r: <{ stage: S }> = { stage: {} }", allows_absent: "  r: <{ stage?: S }> = { stage: {} }" },
];

/// Functions with no declared return, each answering `d` on one path and
/// absence on another.
const MAY_BE_ABSENT: [(&str, &str); 7] = [
    ("null first", "  if (flag) { return null }\n  return d"),
    ("null last", "  if (flag) { return d }\n  return null"),
    ("null in the middle", "  if (flag) { return d }\n  if (flag) { return null }\n  return d"),
    ("falls off the end", "  if (flag) { return d }"),
    ("a value that may be absent first", "  if (flag) { return $M }\n  return d"),
    ("a value that may be absent last", "  if (flag) { return d }\n  return $M"),
    ("a conditional", "  return flag ? d : null"),
];

fn found(plane: &Plane, body: &str) -> Vec<(String, String)> {
    let head = format!(
        "import {{ crm }} from adapters\nc = connect crm\ntype S = <\"Seed\" | \"Series A\">\nfunction take(v: <{0}>) {{\n  return 1\n}}\n",
        plane.ty
    );
    let source = format!("{head}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(&source, &catalog, options) {
        Ok(found) => found.into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect(),
        Err(refused) => panic!("{source}\ndid not parse: {refused:?}"),
    }
}

fn params(plane: &Plane) -> String {
    format!("flag: <boolean>, d: <{}>, xs: <{}>", plane.ty, plane.list)
}

/// `function f` with `body`, and a caller whose `lines` read `f(flag, d, xs)` at `{}`.
fn called(plane: &Plane, body: &str, lines: &str) -> Vec<(String, String)> {
    let params = params(plane);
    let body = body.replace("$M", plane.maybe);
    let lines = lines.replace("{}", "f(flag, d, xs)");
    found(plane, &format!("function f({params}) {{\n{body}\n}}\nfunction g({params}) {{\n{lines}\n  return 1\n}}\n"))
}

/// The three uses that need the answer present, each refused once, with
/// absence named; and the three that allow it, clean.
fn assert_may_be_absent(plane: &Plane, case: &str, answer: impl Fn(&str) -> Vec<(String, String)>) {
    let ty = plane.ty;
    for refused in [format!("  w: <{ty}> = {{}}"), "  r = take({})".to_string(), plane.needs_present.to_string()] {
        let found = answer(&refused);
        assert_eq!(found.len(), 1, "{} plane, {case}, `{refused}` draws one diagnostic: {found:#?}", plane.name);
        assert!(found[0].1.contains("absent"), "{} plane, {case}, `{refused}` names absence: {found:#?}", plane.name);
    }
    for clean in [format!("  w: <{ty} | null> = {{}}"), "  r = take({} ?? d)".to_string(), plane.allows_absent.to_string()] {
        let found = answer(&clean);
        assert!(found.is_empty(), "{} plane, {case}, `{clean}` is clean: {found:#?}", plane.name);
    }
}

#[test]
fn a_function_answering_null_on_one_path_may_be_absent_whatever_the_order() {
    for plane in &PLANES {
        for (case, body) in MAY_BE_ABSENT {
            assert_may_be_absent(plane, case, |lines| called(plane, body, lines));
        }
    }
}

#[test]
fn a_function_ending_in_fail_does_not_fall_off() {
    for plane in &PLANES {
        let body = "  if (flag) { return d }\n  fail(\"no\")";
        assert!(called(plane, body, "  r = take({})").is_empty(), "{} plane", plane.name);
        let body = "  if (flag) { return d } else { fail(\"no\") }";
        assert!(called(plane, body, "  r = take({})").is_empty(), "{} plane", plane.name);
    }
}

#[test]
fn a_function_returning_a_present_value_on_every_path_is_present() {
    for plane in &PLANES {
        let body = "  if (flag) { return d }\n  return d";
        let ty = plane.ty;
        assert!(called(plane, body, &format!("  w: <{ty}> = {{}}\n  r = take({{}})")).is_empty(), "{} plane", plane.name);
    }
}

/// A closure bound to a name, called with `d`.
fn closure_called(plane: &Plane, closure: &str, lines: &str) -> Vec<(String, String)> {
    let params = params(plane);
    let closure = closure.replace("$T", plane.ty);
    let lines = lines.replace("{}", "h(d)");
    found(plane, &format!("function g({params}) {{\n  h = {closure}\n{lines}\n  return 1\n}}\n"))
}

#[test]
fn a_closure_answering_null_on_one_path_may_be_absent() {
    let closures = [
        ("an expression body", "(x: <$T>) => flag ? x : null"),
        ("a block returning null first", "(x: <$T>) => {\n    if (flag) { return null }\n    return x\n  }"),
        ("a block returning null last", "(x: <$T>) => {\n    if (flag) { return x }\n    return null\n  }"),
        ("a block falling off the end", "(x: <$T>) => {\n    if (flag) { return x }\n  }"),
    ];
    for plane in &PLANES {
        for (case, closure) in closures {
            assert_may_be_absent(plane, case, |lines| closure_called(plane, closure, lines));
        }
    }
}

#[test]
fn a_closure_passed_to_map_answers_members_that_may_be_absent() {
    for plane in &PLANES {
        let params = params(plane);
        let mapped = format!("  ys = map({}, (x) => {{\n    if (flag) {{ return null }}\n    return x\n  }})\n", plane.items);
        let refused = found(plane, &format!("function g({params}) {{\n{mapped}  zs = map(ys, (y) => take(y))\n  return 1\n}}\n"));
        assert_eq!(refused.len(), 1, "{} plane: {refused:#?}", plane.name);
        assert!(refused[0].1.contains("absent"), "{} plane: {refused:#?}", plane.name);
        let clean = found(plane, &format!("function g({params}) {{\n{mapped}  zs = map(ys, (y) => take(y ?? d))\n  return 1\n}}\n"));
        assert!(clean.is_empty(), "{} plane: {clean:#?}", plane.name);
    }
}

/// It answers what `flag ? null : null` and `null` answer, at every
/// destination: refused where the type may not be absent, and clean into
/// `<T | null>`, on every plane.
#[test]
fn a_function_whose_every_return_is_null_answers_absent() {
    for plane in &PLANES {
        let ty = plane.ty;
        for body in ["  return null", "  if (flag) { return null }\n  return null"] {
            for use_ in [format!("  w: <{ty}> = {{}}"), format!("  w: <{ty} | null> = {{}}"), "  r = take({})".to_string()] {
                let function = called(plane, body, &use_);
                assert_eq!(function, called(plane, body, &use_.replace("{}", "flag ? null : null")), "{} plane, `{use_}`", plane.name);
                assert_eq!(function, called(plane, body, &use_.replace("{}", "null")), "{} plane, `{use_}`", plane.name);
                assert_eq!(function.len(), usize::from(!use_.contains("| null")), "{} plane, `{use_}`: {function:#?}", plane.name);
            }
        }
    }
}

#[test]
fn a_function_with_no_return_is_unchanged() {
    let plane = &PLANES[1];
    let found = called(plane, "  x = 1", "  {}");
    assert!(found.is_empty(), "{found:#?}");
}

/// `return 3` on one path and `return "x"` on another answer what
/// `flag ? 3 : "x"` answers: `number | text`.
#[test]
fn returns_of_two_types_answer_what_the_conditional_answers() {
    let plane = &PLANES[1];
    let function = called(plane, "  if (flag) { return 3 }\n  return \"x\"", "  w: <boolean> = {}");
    let conditional = called(plane, "  return flag ? 3 : \"x\"", "  w: <boolean> = {}");
    assert_eq!(function.len(), 1, "{function:#?}");
    assert_eq!(function, conditional);
    assert!(function[0].1.contains("number | text"), "{function:#?}");
}



/// A walk's block that ends without returning, beside a path that returns,
/// adds nothing for that landing: the block's value, and so the function's
/// answer, is not absent.
#[test]
fn a_walk_block_ending_without_returning_does_not_make_the_answer_absent() {
    let plane = &PLANES[1];
    let body = "  ys = c-[co:Companies]-> {\n    if (flag) { return d }\n  }\n  return ys";
    let found = called(plane, body, "  w: <number[]> = {}");
    assert!(found.is_empty(), "{found:#?}");
    // The function's own end, reached beside a return, still answers absent:
    // beside a list, that is a choice between a list and null, refused.
    let falls_off = called(plane, "  ys = c-[co:Companies]-> {\n    if (flag) { return d }\n  }\n  if (flag) { return ys }", "  w: <number[]> = {}");
    assert_eq!(falls_off.len(), 1, "{falls_off:#?}");
    assert_eq!(falls_off[0].0, "MOV_LIST_NEVER_ABSENT", "{falls_off:#?}");
}

/// A return the checker cannot type (a field read off a `<json>` value)
/// leaves the function's answer untyped whatever the order of the returns,
/// as `flag ? d : j.x` is.
#[test]
fn a_return_that_cannot_be_typed_leaves_the_answer_untyped_whatever_the_order() {
    let plane = &PLANES[1];
    let answer = |body: &str| {
        let params = "flag: <boolean>, d: <number>, j: <json>";
        found(plane, &format!("function f({params}) {{\n{body}\n}}\nfunction g({params}) {{\n  w: <boolean> = f(flag, d, j)\n  return 1\n}}\n"))
    };
    let conditional = answer("  return flag ? d : j.x");
    assert!(conditional.is_empty(), "{conditional:#?}");
    assert_eq!(answer("  if (flag) { return d }\n  return j.x"), conditional);
    assert_eq!(answer("  if (flag) { return j.x }\n  return d"), conditional);
}

/// Returns that are each a closure merge as closures: the answer is called,
/// and its call answers what both closures answer.
#[test]
fn returns_that_are_each_a_closure_merge_as_closures() {
    let plane = &PLANES[1];
    let body = "  if (flag) { return (x: <number>) => x + 1 }\n  return (x: <number>) => x * 2";
    assert!(called(plane, body, "  h = {}\n  w: <number> = h(1)").is_empty());
    let refused = called(plane, body, "  h = {}\n  w: <text> = h(1)");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].1.contains("number"), "{refused:#?}");
}
