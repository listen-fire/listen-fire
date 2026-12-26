//! The number built ins modelled on Gleam's `int` and `float`
//! (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 1). Where Gleam
//! answers an error the built in answers absent, and a number with no
//! finite answer is absent too: a program is never handed an infinity.
//!
//! An argument is read as `+` reads an operand (only a module that hands
//! back other than it declared makes one of another type); an absent one,
//! or one that reads as no number, answers absent.

use crate::js::Js;

/// The bitwise functions and bases work on whole numbers this far from 0,
/// the most a number holds exactly (`Number.MAX_SAFE_INTEGER`).
const LARGEST_WHOLE: i64 = (1 << 53) - 1;

fn number(value: &Js) -> Option<f64> {
    if value.is_nullish() {
        return None;
    }
    Some(value.to_number()).filter(|x| !x.is_nan())
}

fn finite(x: f64) -> Js {
    if x.is_finite() { Js::Number(x) } else { Js::Null }
}

/// A whole number within `LARGEST_WHOLE` of 0.
fn whole(value: &Js) -> Option<i64> {
    let x = number(value)?;
    (x.fract() == 0.0 && x.abs() <= LARGEST_WHOLE as f64).then_some(x as i64)
}

fn within(n: i128) -> Js {
    if n.unsigned_abs() <= LARGEST_WHOLE as u128 { Js::Number(n as f64) } else { Js::Null }
}

fn both(a: &Js, b: &Js, f: impl FnOnce(f64, f64) -> Js) -> Js {
    match (number(a), number(b)) {
        (Some(a), Some(b)) => f(a, b),
        _ => Js::Null,
    }
}

fn one(x: &Js, f: impl FnOnce(f64) -> Js) -> Js {
    number(x).map_or(Js::Null, f)
}

/// `Number.power(base, exponent)`: a negative base to a fractional exponent
/// has no real answer, 0 to a negative one and a power past the largest
/// number no finite one.
pub fn power(base: &Js, exponent: &Js) -> Js {
    both(base, exponent, |base, exponent| finite(base.powf(exponent)))
}

pub fn max(a: &Js, b: &Js) -> Js {
    both(a, b, |a, b| Js::Number(if b > a { b } else { a }))
}

pub fn min(a: &Js, b: &Js) -> Js {
    both(a, b, |a, b| Js::Number(if b < a { b } else { a }))
}

/// Gleam's `modulo`: the remainder takes the divisor's sign, where `%`'s
/// takes the dividend's (`-3 % 2` is -1, `Number.modulo(-3, 2)` is 1).
pub fn modulo(a: &Js, b: &Js) -> Js {
    both(a, b, |a, b| {
        if b == 0.0 {
            return Js::Null;
        }
        let remainder = a % b;
        finite(if remainder != 0.0 && (remainder < 0.0) != (b < 0.0) { remainder + b } else { remainder })
    })
}

pub fn truncate(x: &Js) -> Js {
    one(x, |x| finite(x.trunc()))
}

pub fn square_root(x: &Js) -> Js {
    one(x, |x| if x < 0.0 { Js::Null } else { finite(x.sqrt()) })
}

pub fn exponential(x: &Js) -> Js {
    one(x, |x| finite(x.exp()))
}

pub fn logarithm(x: &Js) -> Js {
    one(x, |x| if x <= 0.0 { Js::Null } else { finite(x.ln()) })
}

/// `Number.product`, as `Number.sum` adds: an absent member is skipped, and
/// one that reads as no number makes the answer absent.
pub fn product(members: &[Js]) -> Js {
    let answer = members.iter().filter(|m| !m.is_nullish()).map(Js::to_number).fold(1.0, |acc, n| acc * n);
    if answer.is_nan() { Js::Null } else { Js::Number(answer) }
}

/// A negative tolerance is never met, as Gleam's is not.
pub fn loosely_equals(a: &Js, b: &Js, tolerance: &Js) -> Js {
    match (number(a), number(b), number(tolerance)) {
        (Some(a), Some(b), Some(tolerance)) => Js::Bool((a - b).abs() <= tolerance),
        _ => Js::Bool(false),
    }
}

fn base_of(base: &Js) -> Option<u32> {
    whole(base).filter(|b| (2..=36).contains(b)).map(|b| b as u32)
}

/// Upper case digits, and `-` before a negative number, as Gleam writes them.
pub fn to_base_text(n: &Js, base: &Js) -> Js {
    let (Some(n), Some(base)) = (whole(n), base_of(base)) else { return Js::Null };
    let mut rest = n.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit((rest % u64::from(base)) as u32, base).map_or('?', |d| d.to_ascii_uppercase()));
        rest /= u64::from(base);
        if rest == 0 {
            break;
        }
    }
    if n < 0 {
        digits.push('-');
    }
    Js::str(digits.iter().rev().collect::<String>())
}

/// Digits of the base in either letter case, after an optional `-`, and
/// nothing else: no space and no `+`.
pub fn base_parse(text: &Js, base: &Js) -> Js {
    let Some(base) = base_of(base) else { return Js::Null };
    if text.is_nullish() {
        return Js::Null;
    }
    let text = text.to_js_string();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text.as_str()),
    };
    if digits.is_empty() {
        return Js::Null;
    }
    let mut value: i128 = 0;
    for c in digits.chars() {
        let Some(digit) = c.to_digit(base) else { return Js::Null };
        value = value * i128::from(base) + i128::from(digit);
        if value > i128::from(LARGEST_WHOLE) {
            return Js::Null;
        }
    }
    // -0 is 0.
    within(if negative && value != 0 { -value } else { value })
}

#[derive(Clone, Copy)]
pub enum Bits {
    And,
    Or,
    ExclusiveOr,
}

/// As two's complement of any width, as Gleam's on Erlang: a negative
/// number has every bit above its own set.
pub fn bitwise(bits: Bits, a: &Js, b: &Js) -> Js {
    let (Some(a), Some(b)) = (whole(a), whole(b)) else { return Js::Null };
    within(i128::from(match bits {
        Bits::And => a & b,
        Bits::Or => a | b,
        Bits::ExclusiveOr => a ^ b,
    }))
}

pub fn bitwise_not(n: &Js) -> Js {
    whole(n).map_or(Js::Null, |n| within(i128::from(!n)))
}

#[derive(Clone, Copy)]
pub enum Shift {
    Left,
    Right,
}

/// A shift by a negative count shifts the other way, as Erlang's `bsl` and
/// `bsr` do; to the right it keeps the sign.
pub fn shift(direction: Shift, n: &Js, by: &Js) -> Js {
    let (Some(n), Some(by)) = (whole(n), whole(by)) else { return Js::Null };
    let left = match direction {
        Shift::Left => by,
        Shift::Right => -by,
    };
    let n = i128::from(n);
    if left >= 0 {
        // Any bit moved 64 places is past the largest whole number.
        if n == 0 {
            return Js::Number(0.0);
        }
        if left >= 64 {
            return Js::Null;
        }
        within(n << (left as u32))
    } else {
        within(n >> ((-left).min(127) as u32))
    }
}

#[cfg(test)]
mod tests {
    use crate::js::Js;
    use crate::stdlib::{Surroundings, apply_namespaced};

    fn call(id: &str, args: &[Js]) -> Js {
        let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Default::default() };
        apply_namespaced(id, args, around).unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }

    fn n(x: f64) -> Js {
        Js::Number(x)
    }

    fn s(text: &str) -> Js {
        Js::str(text)
    }

    /// `Js` has no `PartialEq`: two plain answers are compared by how they print.
    fn same(left: Js, right: Js, what: &str) {
        assert_eq!(format!("{left:?}"), format!("{right:?}"), "{what}");
    }

    fn numbers(id: &str, rows: &[(&[f64], Option<f64>)]) {
        for (args, answer) in rows {
            let given: Vec<Js> = args.iter().map(|x| n(*x)).collect();
            same(call(id, &given), answer.map_or(Js::Null, n), &format!("{id}{args:?}"));
        }
    }

    #[test]
    fn power_is_absent_where_no_finite_real_answer_is() {
        numbers(
            "number.power",
            &[
                (&[2.0, 10.0], Some(1024.0)),
                (&[2.0, -1.0], Some(0.5)),
                (&[4.0, 0.5], Some(2.0)),
                (&[-8.0, 3.0], Some(-512.0)),
                (&[0.0, 0.0], Some(1.0)),
                (&[-8.0, 0.5], None),
                (&[0.0, -1.0], None),
                (&[10.0, 400.0], None),
            ],
        );
    }

    #[test]
    fn max_and_min_take_two_numbers() {
        numbers("number.max", &[(&[3.0, 7.0], Some(7.0)), (&[7.0, 3.0], Some(7.0)), (&[-1.0, -2.0], Some(-1.0))]);
        numbers("number.min", &[(&[3.0, 7.0], Some(3.0)), (&[7.0, 3.0], Some(3.0)), (&[-1.0, -2.0], Some(-2.0))]);
    }

    #[test]
    fn modulo_takes_the_sign_of_the_divisor() {
        numbers(
            "number.modulo",
            &[
                (&[-3.0, 2.0], Some(1.0)),
                (&[3.0, -2.0], Some(-1.0)),
                (&[13.0, 3.0], Some(1.0)),
                (&[-13.0, -3.0], Some(-1.0)),
                (&[6.0, 3.0], Some(0.0)),
                (&[5.5, -2.0], Some(-0.5)),
                (&[5.0, 0.0], None),
            ],
        );
    }

    #[test]
    fn truncate_drops_the_fraction_towards_zero() {
        numbers("number.truncate", &[(&[-1.5], Some(-1.0)), (&[2.9], Some(2.0)), (&[7.0], Some(7.0))]);
    }

    #[test]
    fn square_root_exponential_and_logarithm_are_absent_outside_their_domain() {
        numbers("number.square_root", &[(&[16.0], Some(4.0)), (&[0.0], Some(0.0)), (&[-4.0], None)]);
        numbers("number.exponential", &[(&[0.0], Some(1.0)), (&[1000.0], None)]);
        numbers("number.logarithm", &[(&[1.0], Some(0.0)), (&[0.0], None), (&[-1.0], None)]);
        same(call("number.exponential", &[n(1.0)]), n(std::f64::consts::E), "e");
        same(call("number.logarithm", &[n(std::f64::consts::E)]), n(1.0), "ln e");
    }

    #[test]
    fn product_takes_members_as_number_sum_does() {
        let list = |xs: Vec<Js>| Js::array(xs);
        same(call("number.product", &[list(vec![n(2.0), n(3.0), n(5.0)])]), n(30.0), "product");
        same(call("number.product", &[list(vec![])]), n(1.0), "empty");
        same(call("number.product", &[list(vec![n(2.0), Js::Null, n(4.0)])]), n(8.0), "absent skipped");
        same(call("number.product", &[Js::Null]), n(1.0), "no list");
        same(call("number.product", &[list(vec![n(2.0), s("3")])]), n(6.0), "text read as plus reads it");
    }

    #[test]
    fn loosely_equals_meets_a_tolerance_that_is_not_negative() {
        let at = |a: f64, b: f64, t: f64| call("number.loosely_equals", &[n(a), n(b), n(t)]);
        same(at(1.0, 1.05, 0.1), Js::Bool(true), "within");
        same(at(1.0, 1.2, 0.1), Js::Bool(false), "outside");
        same(at(1.0, 1.1, 0.1), Js::Bool(false), "1.1 less 1 is a hair over 0.1 as a binary fraction");
        same(at(1.0, 1.0, 0.0), Js::Bool(true), "equal");
        same(at(1.0, 1.0, -1.0), Js::Bool(false), "a negative tolerance is never met");
    }

    #[test]
    fn to_base_text_writes_upper_case_digits() {
        let at = |x: f64, base: f64| call("number.to_base_text", &[n(x), n(base)]);
        same(at(255.0, 16.0), s("FF"), "hex");
        same(at(-10.0, 2.0), s("-1010"), "negative");
        same(at(0.0, 2.0), s("0"), "zero");
        same(at(35.0, 36.0), s("Z"), "base 36");
        same(at(9_007_199_254_740_991.0, 36.0), s("2GOSA7PA2GV"), "the largest whole number");
        same(at(10.0, 37.0), Js::Null, "base past 36");
        same(at(10.0, 1.0), Js::Null, "base below 2");
        same(at(10.0, 2.5), Js::Null, "fractional base");
        same(at(1.5, 2.0), Js::Null, "fraction");
        same(at(9_007_199_254_740_992.0, 2.0), Js::Null, "past the largest whole number");
    }

    #[test]
    fn base_parse_reads_digits_of_a_base_and_a_leading_minus() {
        let at = |text: &str, base: f64| call("number.base_parse", &[s(text), n(base)]);
        same(at("ff", 16.0), n(255.0), "lower case");
        same(at("FF", 16.0), n(255.0), "upper case");
        same(at("-1010", 2.0), n(-10.0), "negative");
        same(at("z", 36.0), n(35.0), "base 36");
        same(at("12", 2.0), Js::Null, "no digit of the base");
        same(at("", 10.0), Js::Null, "empty");
        same(at("-", 10.0), Js::Null, "only a minus");
        same(at(" 1", 10.0), Js::Null, "a space");
        same(at("+1", 10.0), Js::Null, "a plus");
        same(at("1", 1.0), Js::Null, "base below 2");
        same(at("1", 37.0), Js::Null, "base past 36");
        same(at("20000000000000", 16.0), Js::Null, "past the largest whole number");
    }

    #[test]
    fn bitwise_functions_work_on_whole_numbers_as_twos_complement() {
        numbers("number.bitwise_and", &[(&[12.0, 10.0], Some(8.0)), (&[-1.0, 10.0], Some(10.0)), (&[1.5, 1.0], None)]);
        numbers("number.bitwise_or", &[(&[12.0, 10.0], Some(14.0)), (&[-8.0, 1.0], Some(-7.0))]);
        numbers("number.bitwise_exclusive_or", &[(&[12.0, 10.0], Some(6.0)), (&[-1.0, 0.0], Some(-1.0))]);
        numbers("number.bitwise_not", &[(&[5.0], Some(-6.0)), (&[-1.0], Some(0.0)), (&[0.5], None)]);
        numbers(
            "number.bitwise_shift_left",
            &[(&[1.0, 4.0], Some(16.0)), (&[-3.0, 2.0], Some(-12.0)), (&[1.0, 52.0], Some(4_503_599_627_370_496.0)), (&[1.0, 53.0], None), (&[1.0, 1.5], None)],
        );
        numbers("number.bitwise_shift_right", &[(&[-16.0, 2.0], Some(-4.0)), (&[16.0, 2.0], Some(4.0)), (&[-1.0, 60.0], Some(-1.0)), (&[5.0, 100.0], Some(0.0))]);
        // Past the largest whole number, in or out, is absent.
        let largest = 9_007_199_254_740_991.0;
        numbers("number.bitwise_and", &[(&[largest + 1.0, 1.0], None)]);
        numbers("number.bitwise_not", &[(&[largest], None)]);
    }

    #[test]
    fn an_absent_argument_answers_absent() {
        for (id, arity) in [("number.power", 2), ("number.modulo", 2), ("number.square_root", 1), ("number.to_base_text", 2), ("number.bitwise_and", 2), ("number.bitwise_not", 1)] {
            let mut args = vec![n(2.0); arity];
            args[0] = Js::Null;
            same(call(id, &args), Js::Null, id);
        }
        same(call("number.base_parse", &[Js::Null, n(10.0)]), Js::Null, "base_parse");
    }
}
