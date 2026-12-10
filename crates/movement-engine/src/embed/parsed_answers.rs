//! 0.17's rewrites of a function that reads a value as one type, given a
//! value whose type the checker knows: `Number.parse(n)` is `n`, the retired
//! `Date.from(x)` and `DateTime.from(x)` are named by what `x` is. Each old
//! call (evaluated as the engine evaluates it; the checker now refuses it)
//! is held here to its rewrite over the values its type allows, and over
//! the values a module may hand back that its declared type does not allow,
//! where the answers differ and the rewrite goes by the declared type.
use super::text_joined::held_answer;
use crate::js::Js;
use serde_json::{Value as Json, json};

fn answer(text: &str, x: &Json) -> Js {
    held_answer(text, json!({ "x": x, "big": 1e308 }))
}

/// The same value: numbers by `same_value` (`NaN` is itself), text by its
/// characters.
fn same(a: &Js, b: &Js) -> bool {
    match (a, b) {
        (Js::Number(x), Js::Number(y)) => x == y || (x.is_nan() && y.is_nan()),
        _ => format!("{a:?}") == format!("{b:?}"),
    }
}

/// A number is its own number, present or absent. An infinite one (a sum
/// past the largest number) the old call answered absent: the rewrite is
/// made only with `--all`.
#[test]
fn number_parse_of_a_number_is_the_number_unless_it_is_infinite() {
    for x in [json!(7), json!(1.5), json!(-0.0), json!(0), json!(1.7e12), json!(-3.25), Json::Null] {
        let (old, new) = (answer("Number.parse(x)", &x), answer("x", &x));
        assert!(same(&old, &new), "{x}: {old:?} against {new:?}");
    }
    for (old, new) in [("Number.parse(big * 10)", "big * 10"), ("Number.parse(-big * 10)", "-big * 10")] {
        assert!(matches!(answer(old, &Json::Null), Js::Null), "{old}");
        assert!(matches!(answer(new, &Json::Null), Js::Number(n) if n.is_infinite()), "{new}");
    }
    // Arithmetic answers absent where JavaScript answers NaN or an
    // infinity of a division: neither reaches the call.
    for divided in ["1 / 0", "0 / 0"] {
        assert!(matches!(answer(divided, &Json::Null), Js::Null), "{divided}");
    }
}

/// A module that declared a number and hands back text: the old call read
/// the number out of it, the value itself is the text (the rewrite goes by
/// the declared type).
#[test]
fn number_parse_of_a_number_held_as_text_read_it_where_the_value_itself_is_the_text() {
    for (held, old) in [("7", Some(7.0)), (" 7 ", Some(7.0)), ("1,000", None), ("", None)] {
        let x = json!(held);
        match (answer("Number.parse(x)", &x), old) {
            (Js::Number(n), Some(want)) => assert_eq!(n, want, "{held:?}"),
            (Js::Null, None) => {}
            (other, _) => panic!("{held:?}: {other:?}"),
        }
        assert!(same(&answer("x", &x), &Js::str(held)), "{held:?}");
    }
}
