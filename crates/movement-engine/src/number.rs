//! The number built ins modelled on Gleam's `int` and `float`
//! (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 1). Where Gleam
//! answers an error the built in answers absent, and a number with no
//! finite answer is absent too: a program is never handed an infinity.

#[cfg(test)]
mod tests {
    use crate::js::Js;
    use crate::stdlib::{Surroundings, apply_namespaced};

    fn call(id: &str, args: &[Js]) -> Js {
        let around = Surroundings { services: crate::env_services::current(), now: Some(0.0) };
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
