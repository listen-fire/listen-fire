//! The assertion every test of a value handed to a declared type (a call's
//! argument, a typed variable, a return) runs on each refusal it is told: a
//! refusal that prints the type asked for and the type given never prints
//! the same type on both sides. A refusal of those codes in words this file
//! cannot read fails, so a new phrasing cannot slip past unread.
#![allow(dead_code)]

/// The codes a value handed to a declared type is refused under.
const FIT_CODES: [&str; 4] = ["MOV_CALL_ARG_TYPE", "MOV_BINDING_TYPE", "MOV_RETURN_TYPE", "MOV_WRITE_FIELD_TYPE"];

/// The words that open the type asked for, and those that open the type
/// given, in a refusal that prints both.
const TWO_SIDED: [(&str, &str); 9] = [
    (" expects ", " hands it is "),
    (" expects ", ", but this argument is "),
    (" is declared ", ", but this is "),
    (" returns ", ", but this value is "),
    (" takes ", ", but the value given for it is "),
    (" expects ", ", but this is "),
    (" is declared ", ", but this value is "),
    (" returns ", ", but this is "),
    (" is ", ", but this expression produces "),
];

/// Words of a refusal that prints one type, or none: a key missing or
/// lacked, a node's field it lacks, a member or value that may be absent,
/// a record or file a value type takes neither of, a brand, an option.
const ONE_SIDED: [&str; 17] = [
    " is missing the key",
    " has none of its keys",
    " has no key",
    ", and it has no `",
    " have no key",
    " whose keys are data",
    " may be absent",
    " may hold ",
    " is required, but ",
    " a record type takes a record",
    " is not one of ",
    " such a union is no ",
    " not a value",
    " is absent, and this type may not be",
    " never returns a value",
    ", and this is a record",
    " does not fit: ",
];

/// Fails where `said`, told under `code`, prints the same type on both
/// sides, or is a fit's refusal in words this file cannot read.
pub fn sides_differ(code: &str, said: &str) {
    if !FIT_CODES.contains(&code) {
        return;
    }
    let mut read = false;
    for (asked, given) in TWO_SIDED {
        let Some(then) = said.rfind(given) else { continue };
        let Some(at) = said[..then].rfind(asked) else { continue };
        read = true;
        let asked_ty = said[at + asked.len()..then].split(" for '").next().unwrap_or_default().trim();
        let given_ty = said[then + given.len()..].split(" — ").next().unwrap_or_default().trim();
        assert_ne!(asked_ty, given_ty, "the same type on both sides: {code} {said}");
    }
    if !read && !ONE_SIDED.iter().any(|words| said.contains(words)) {
        panic!("a refusal this test cannot read, so it cannot say its two sides differ: {code} {said}");
    }
}

/// `check_source`, with every error it tells read by `sides_differ`.
pub fn check_source(source: &str, catalog: &movement_parser::catalog::types::CatalogSnapshot, options: movement_checker::CheckOptions) -> Result<Vec<movement_checker::Diagnostic>, movement_checker::ParseRefusal> {
    let found = movement_checker::check_source(source, catalog, options)?;
    found.iter().filter(|d| d.is_error()).for_each(|d| sides_differ(&d.code, &d.message));
    Ok(found)
}
