//! The text built ins modelled on Gleam's `string`
//! (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 3).

#[cfg(test)]
mod tests {
    use crate::js::Js;
    use crate::limits::Limits;
    use crate::stdlib::{Surroundings, apply_flat, apply_namespaced};
    use serde_json::{Value, json};

    const CAFE: &str = "Cafe\u{301}";
    const ACCENT: &str = "e\u{301}";
    const FLAG: &str = "🇩🇪";

    fn js(value: &Value) -> Js {
        match value {
            Value::Null => Js::Null,
            Value::Bool(b) => Js::Bool(*b),
            Value::Number(n) => Js::Number(n.as_f64().unwrap()),
            Value::String(s) => Js::str(s.as_str()),
            Value::Array(items) => Js::array(items.iter().map(js).collect()),
            Value::Object(_) => panic!("a plain value is enough here"),
        }
    }

    fn plain(value: &Js) -> Value {
        match value {
            Js::Undefined | Js::Null => Value::Null,
            Js::Bool(b) => json!(b),
            Js::Number(n) if n.fract() == 0.0 => json!(*n as i64),
            Js::Number(n) => json!(n),
            Js::Array(items) => Value::Array(items.items().iter().map(plain).collect()),
            other => json!(other.to_js_string()),
        }
    }

    fn around(limits: Limits) -> Surroundings<'static> {
        Surroundings { services: crate::env_services::current(), now: Some(0.0), limits }
    }

    fn answer(id: &str, args: Value) -> Value {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        match apply_namespaced(id, &args, around(Limits::default())) {
            Ok(value) => plain(&value),
            Err(error) => panic!("{id}: {error:?}"),
        }
    }

    fn failure(id: &str, args: Value, limits: Limits) -> String {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        match apply_namespaced(id, &args, around(limits)) {
            Ok(value) => panic!("{id} answered {value:?}"),
            Err(crate::eval::EvalError::Limit(limit)) => format!("{} {}", limit.code, limit.message),
            Err(crate::eval::EvalError::Thrown { message, .. }) => message,
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn text_length_counts_what_a_person_sees_as_one_character() {
        let length = |text: &str| plain(&apply_flat("length", &[Js::str(text)]).unwrap());
        assert_eq!(length(FLAG), json!(1));
        assert_eq!(length(CAFE), json!(4));
        assert_eq!(length("a😀"), json!(2));
        assert_eq!(length("👩‍👩‍👧"), json!(1));
        assert_eq!(plain(&apply_flat("length", &[Js::array(vec![Js::Null, Js::Null])]).unwrap()), json!(2));
    }

    #[test]
    fn starts_with_and_ends_with_compare_whole_characters() {
        assert_eq!(answer("text.starts_with", json!(["Osprey", "Os"])), json!(true));
        assert_eq!(answer("text.starts_with", json!(["Osprey", ""])), json!(true));
        assert_eq!(answer("text.starts_with", json!(["Osprey", "os"])), json!(false));
        assert_eq!(answer("text.ends_with", json!([CAFE, ACCENT])), json!(true));
        assert_eq!(answer("text.ends_with", json!([CAFE, "e"])), json!(false));
        assert_eq!(answer("text.ends_with", json!([CAFE, ""])), json!(true));
        assert_eq!(answer("text.starts_with", json!(["ab", "abc"])), json!(false));
    }

    #[test]
    fn replace_all_replaces_every_match_as_written() {
        assert_eq!(answer("text.replace_all", json!(["a-b-c", "-", "+"])), json!("a+b+c"));
        assert_eq!(answer("text.replace_all", json!(["abc", "", "+"])), json!("abc"));
        assert_eq!(answer("text.replace_all", json!(["a.a", "a", "$&"])), json!("$&.$&"));
        assert_eq!(answer("text.replace_all", json!(["aaa", "aa", "b"])), json!("ba"));
        assert_eq!(answer("text.replace_all", json!([CAFE, "e", "o"])), json!(CAFE));
    }

    #[test]
    fn the_trims_remove_whitespace_at_one_end_as_text_trim_reads_it() {
        assert_eq!(answer("text.trim_start", json!(["  a  "])), json!("a  "));
        assert_eq!(answer("text.trim_end", json!(["  a  "])), json!("  a"));
        assert_eq!(answer("text.trim_start", json!(["\u{a0}\u{85}a"])), json!("a"));
    }

    #[test]
    fn a_prefix_or_suffix_is_removed_only_where_it_is() {
        assert_eq!(answer("text.remove_prefix", json!(["Re: Hi", "Re: "])), json!("Hi"));
        assert_eq!(answer("text.remove_prefix", json!(["Hi", "Re: "])), json!("Hi"));
        assert_eq!(answer("text.remove_suffix", json!(["report.pdf", ".pdf"])), json!("report"));
        assert_eq!(answer("text.remove_suffix", json!([CAFE, "e"])), json!(CAFE));
    }

    #[test]
    fn crop_and_split_once_cut_at_the_first_match() {
        assert_eq!(answer("text.crop", json!(["The Lone Gunmen", "Lone"])), json!("Lone Gunmen"));
        assert_eq!(answer("text.crop", json!(["The Lone Gunmen", "Solo"])), json!("The Lone Gunmen"));
        assert_eq!(answer("text.crop", json!(["abc", ""])), json!("abc"));
        assert_eq!(answer("text.split_once", json!(["a=b=c", "="])), json!(["a", "b=c"]));
        assert_eq!(answer("text.split_once", json!(["abc", "="])), json!(null));
        assert_eq!(answer("text.split_once", json!(["abc", ""])), json!(["", "abc"]));
    }

    #[test]
    fn repeat_builds_nothing_for_no_times_and_fails_past_the_text_limit_before_building() {
        assert_eq!(answer("text.repeat", json!(["ab", 3])), json!("ababab"));
        assert_eq!(answer("text.repeat", json!(["ab", 0])), json!(""));
        assert_eq!(answer("text.repeat", json!(["ab", -1])), json!(""));
        let small = Limits { max_text_bytes: 5, ..Limits::default() };
        let said = failure("text.repeat", json!(["ab", 3]), small);
        assert!(said.starts_with("MOVENG_LIMIT_TEXT_SIZE Text.repeat would build a text of 6 bytes"), "{said}");
        let said = failure("text.repeat", json!(["ab", 1.5]), Limits::default());
        assert_eq!(said, "Text.repeat's times must be a whole number, and this is 1.5");
    }

    #[test]
    fn capitalise_upper_cases_the_first_character_and_lower_cases_the_rest() {
        assert_eq!(answer("text.capitalise", json!(["hELLO"])), json!("Hello"));
        assert_eq!(answer("text.capitalise", json!([format!("{ACCENT}cole")])), json!("E\u{301}cole"));
        assert_eq!(answer("text.capitalise", json!([""])), json!(""));
    }

    #[test]
    fn first_last_and_pop_grapheme_take_one_whole_character() {
        assert_eq!(answer("text.first", json!([format!("{FLAG}x")])), json!(FLAG));
        assert_eq!(answer("text.first", json!([""])), json!(null));
        assert_eq!(answer("text.last", json!([CAFE])), json!(ACCENT));
        assert_eq!(answer("text.last", json!([""])), json!(null));
        assert_eq!(answer("text.pop_grapheme", json!([format!("{FLAG}x")])), json!([FLAG, "x"]));
        assert_eq!(answer("text.pop_grapheme", json!([""])), json!(null));
    }

    #[test]
    fn slice_takes_a_start_and_an_end_each_counted_from_the_end_when_negative() {
        assert_eq!(answer("text.slice", json!([CAFE, 1, -1])), json!("af"));
        assert_eq!(answer("text.slice", json!([CAFE, 2])), json!(format!("f{ACCENT}")));
        assert_eq!(answer("text.slice", json!([CAFE, -2])), json!(format!("f{ACCENT}")));
        assert_eq!(answer("text.slice", json!([CAFE, 3, 1])), json!(""));
        assert_eq!(answer("text.slice", json!([CAFE, -9, 9])), json!(CAFE));
        assert_eq!(answer("text.slice", json!([CAFE, 1, null])), json!(format!("af{ACCENT}")));
        assert_eq!(failure("text.slice", json!([CAFE, 0.5]), Limits::default()), "Text.slice's start must be a whole number, and this is 0.5");
    }

    #[test]
    fn drop_start_and_drop_end_leave_out_whole_characters() {
        assert_eq!(answer("text.drop_start", json!([CAFE, 1])), json!(format!("af{ACCENT}")));
        assert_eq!(answer("text.drop_start", json!([CAFE, 0])), json!(CAFE));
        assert_eq!(answer("text.drop_start", json!([CAFE, 9])), json!(""));
        assert_eq!(answer("text.drop_end", json!([CAFE, 1])), json!("Caf"));
        assert_eq!(answer("text.drop_end", json!([CAFE, -1])), json!(CAFE));
    }

    #[test]
    fn a_pad_repeats_and_is_cut_to_fit_in_whole_characters() {
        assert_eq!(answer("text.pad_start", json!(["7", 3, "0"])), json!("007"));
        assert_eq!(answer("text.pad_start", json!(["7", 4, "ab"])), json!("aba7"));
        assert_eq!(answer("text.pad_start", json!(["abc", 2, "0"])), json!("abc"));
        assert_eq!(answer("text.pad_start", json!(["7", 3, ""])), json!("7"));
        assert_eq!(answer("text.pad_start", json!([FLAG, 3, "-"])), json!(format!("--{FLAG}")));
        assert_eq!(answer("text.pad_end", json!(["7", 3, "0"])), json!("700"));
        assert_eq!(answer("text.pad_end", json!(["7", 4, "ab"])), json!("7aba"));
        assert_eq!(answer("text.pad_end", json!(["7", 3, FLAG])), json!(format!("7{FLAG}{FLAG}")));
        let small = Limits { max_text_bytes: 5, ..Limits::default() };
        assert!(failure("text.pad_end", json!(["7", 9, "0"]), small).starts_with("MOVENG_LIMIT_TEXT_SIZE Text.padEnd would build a text of 9 bytes"));
    }

    #[test]
    fn reverse_and_to_graphemes_keep_each_character_whole() {
        assert_eq!(answer("text.reverse", json!([CAFE])), json!(format!("{ACCENT}faC")));
        assert_eq!(answer("text.reverse", json!([format!("a{FLAG}")])), json!(format!("{FLAG}a")));
        assert_eq!(answer("text.to_graphemes", json!([CAFE])), json!(["C", "a", "f", ACCENT]));
        assert_eq!(answer("text.to_graphemes", json!([""])), json!([]));
    }

    #[test]
    fn code_points_go_both_ways_and_one_that_is_no_unicode_scalar_value_is_absent() {
        assert_eq!(answer("text.to_code_points", json!([ACCENT])), json!([101, 769]));
        assert_eq!(answer("text.to_code_points", json!([""])), json!([]));
        assert_eq!(answer("text.from_code_point", json!([[67, 97, 102, 101, 769]])), json!(CAFE));
        assert_eq!(answer("text.from_code_point", json!([[]])), json!(""));
        for invalid in [json!([55357]), json!([-1]), json!([1114112]), json!([65.5]), json!(["A"])] {
            assert_eq!(answer("text.from_code_point", json!([invalid])), json!(null), "{invalid}");
        }
    }

    #[test]
    fn an_absent_text_answers_absent_and_an_absent_test_is_false() {
        for id in ["text.trim_start", "text.capitalise", "text.reverse", "text.first", "text.pop_grapheme"] {
            assert_eq!(answer(id, json!([null])), json!(null), "{id}");
        }
        assert_eq!(answer("text.replace_all", json!([null, "a", "b"])), json!(null));
        assert_eq!(answer("text.slice", json!([null, 1])), json!(null));
        assert_eq!(answer("text.starts_with", json!([null, "a"])), json!(false));
        assert_eq!(answer("text.to_graphemes", json!([null])), json!([]));
    }
}
