//! The text built-ins modelled on Gleam's `string`
//! (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 3). Each answers a
//! fixed type, its library row's; what is theirs alone is which arguments
//! count characters, so a literal with a fraction is refused where it is
//! written.

/// Whether the built-in (`TEXT.STARTS_WITH`) answers a test of its texts,
/// so refuses one that may be absent, as `Number.abs` refuses a number.
pub fn tests_its_text(builtin: &str) -> bool {
    matches!(builtin, "TEXT.STARTS_WITH" | "TEXT.ENDS_WITH")
}

/// The arguments of `function` that are a count, a length or a place in a
/// text: whole numbers.
pub fn whole_number_args(function: &str) -> &'static [usize] {
    match function {
        "text.repeat" | "text.drop_start" | "text.drop_end" | "text.pad_start" | "text.pad_end" => &[1],
        "text.slice" => &[1, 2],
        _ => &[],
    }
}
