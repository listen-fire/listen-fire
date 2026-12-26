//! The text built ins modelled on Gleam's `string`
//! (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 3).
//!
//! Every count, cut and match is by what a person sees as one character, a
//! grapheme cluster as Unicode's extended rules draw it (the owner's ruling,
//! 2026-12-26): a flag, a family emoji and an accent written as two code
//! points are each one. So a match must start and end where characters do:
//! `e` is not a suffix of "Café" written with a combining accent.
//!
//! An absent text answers absent, as `Text.trim` does; a test of one is
//! false, as `Number.looselyEquals` of an absent number is. A count, a
//! length or a place that is no whole number fails the run naming it, and a
//! function that can build a long text (`repeat`, the pads) holds its answer
//! to the host's text limit before it builds it.

use unicode_segmentation::UnicodeSegmentation;

use crate::eval::EvalError;
use crate::js::{self, Js};
use crate::limits::{LimitExceeded, Limits};
use crate::list_builtins::whole;

/// A text's characters, as a person sees them.
pub fn graphemes(text: &str) -> Vec<&str> {
    text.graphemes(true).collect()
}

/// `Text.length` of a text.
pub fn length(text: &str) -> usize {
    text.graphemes(true).count()
}

fn text_of(value: &Js) -> Option<String> {
    (!value.is_nullish()).then(|| value.to_js_string())
}

/// The answer of a function that answers text: absent where any text it
/// reads is absent.
fn texts<const N: usize>(values: [&Js; N], answer: impl FnOnce([String; N]) -> Result<Js, EvalError>) -> Result<Js, EvalError> {
    let mut read: [String; N] = std::array::from_fn(|_| String::new());
    for (slot, value) in read.iter_mut().zip(values) {
        match text_of(value) {
            Some(text) => *slot = text,
            None => return Ok(Js::Null),
        }
    }
    answer(read)
}

/// Where `needle`'s characters start in `hay`'s at or after `from`, matched
/// character by character.
fn find(hay: &[&str], needle: &[&str], from: usize) -> Option<usize> {
    (from..=hay.len().checked_sub(needle.len())?).find(|&at| hay[at..at + needle.len()] == *needle)
}

fn joined(characters: &[&str]) -> Js {
    Js::str(characters.concat())
}

pub fn starts_with(text: &Js, prefix: &Js) -> Js {
    match (text_of(text), text_of(prefix)) {
        (Some(text), Some(prefix)) => Js::Bool(graphemes(&text).starts_with(&graphemes(&prefix))),
        _ => Js::Bool(false),
    }
}

pub fn ends_with(text: &Js, suffix: &Js) -> Js {
    match (text_of(text), text_of(suffix)) {
        (Some(text), Some(suffix)) => Js::Bool(graphemes(&text).ends_with(&graphemes(&suffix))),
        _ => Js::Bool(false),
    }
}

/// Every match, left to right, replaced by `with` as written: no `$&`.
pub fn replace_all(text: &Js, each: &Js, with: &Js) -> Result<Js, EvalError> {
    texts([text, each, with], |[text, each, with]| {
        let (hay, needle) = (graphemes(&text), graphemes(&each));
        if needle.is_empty() {
            return Ok(Js::str(text.as_str()));
        }
        let (mut out, mut at) = (String::new(), 0);
        while let Some(found) = find(&hay, &needle, at) {
            out.push_str(&hay[at..found].concat());
            out.push_str(&with);
            at = found + needle.len();
        }
        out.push_str(&hay[at..].concat());
        Ok(Js::str(out))
    })
}

pub fn trim_start(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| Ok(Js::str(text.trim_start())))
}

pub fn trim_end(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| Ok(Js::str(text.trim_end())))
}

pub fn remove_prefix(text: &Js, prefix: &Js) -> Result<Js, EvalError> {
    texts([text, prefix], |[text, prefix]| {
        let (all, prefix) = (graphemes(&text), graphemes(&prefix));
        Ok(if all.starts_with(&prefix) { joined(&all[prefix.len()..]) } else { Js::str(text.as_str()) })
    })
}

pub fn remove_suffix(text: &Js, suffix: &Js) -> Result<Js, EvalError> {
    texts([text, suffix], |[text, suffix]| {
        let (all, suffix) = (graphemes(&text), graphemes(&suffix));
        Ok(if all.ends_with(&suffix) { joined(&all[..all.len() - suffix.len()]) } else { Js::str(text.as_str()) })
    })
}

/// The text from the first match of `before` on; no match is the whole text.
pub fn crop(text: &Js, before: &Js) -> Result<Js, EvalError> {
    texts([text, before], |[text, before]| {
        let all = graphemes(&text);
        Ok(match find(&all, &graphemes(&before), 0) {
            Some(at) => joined(&all[at..]),
            None => Js::str(text.as_str()),
        })
    })
}

/// What comes before the first match of `on` and what comes after it, or
/// absent where there is none. An empty `on` matches at the start, as
/// `Text.startsWith` finds an empty prefix.
pub fn split_once(text: &Js, on: &Js) -> Result<Js, EvalError> {
    texts([text, on], |[text, on]| {
        let (all, on) = (graphemes(&text), graphemes(&on));
        Ok(match find(&all, &on, 0) {
            Some(at) => Js::array(vec![joined(&all[..at]), joined(&all[at + on.len()..])]),
            None => Js::Null,
        })
    })
}

/// The answer's size, held to the text limit before anything is built.
fn within_limit(call: &str, bytes: u128, limits: &Limits) -> Result<(), EvalError> {
    if bytes > limits.max_text_bytes as u128 {
        return Err(EvalError::Limit(LimitExceeded::built_text(call, bytes, limits.max_text_bytes)));
    }
    Ok(())
}

pub fn repeat(text: &Js, times: &Js, limits: &Limits) -> Result<Js, EvalError> {
    let times = whole(times, "Text.repeat", "times")?.max(0) as u128;
    texts([text], |[text]| {
        within_limit("Text.repeat", text.len() as u128 * times, limits)?;
        Ok(Js::str(text.repeat(times as usize)))
    })
}

pub fn capitalise(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| {
        let all = graphemes(&text);
        Ok(match all.split_first() {
            Some((first, rest)) => Js::str(js::to_upper_case(first) + &js::to_lower_case(&rest.concat())),
            None => Js::str(""),
        })
    })
}

pub fn first(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| Ok(graphemes(&text).first().map_or(Js::Null, |c| Js::str(*c))))
}

pub fn last(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| Ok(graphemes(&text).last().map_or(Js::Null, |c| Js::str(*c))))
}

/// A place in a text of `count` characters, a negative one from its end, as
/// JavaScript's `slice` reads it.
fn place(at: i64, count: usize) -> usize {
    let count = count as i64;
    (if at < 0 { count + at } else { at }).clamp(0, count) as usize
}

/// From `start` up to, not including, `end`; no `end` is to the end.
pub fn slice(text: &Js, start: &Js, end: &Js) -> Result<Js, EvalError> {
    let start = whole(start, "Text.slice", "start")?;
    let end = if end.is_nullish() { None } else { Some(whole(end, "Text.slice", "end")?) };
    texts([text], |[text]| {
        let all = graphemes(&text);
        let (from, to) = (place(start, all.len()), end.map_or(all.len(), |end| place(end, all.len())));
        Ok(if from >= to { Js::str("") } else { joined(&all[from..to]) })
    })
}

pub fn drop_start(text: &Js, count: &Js) -> Result<Js, EvalError> {
    let count = whole(count, "Text.dropStart", "count")?;
    texts([text], |[text]| {
        let all = graphemes(&text);
        Ok(joined(&all[count.clamp(0, all.len() as i64) as usize..]))
    })
}

pub fn drop_end(text: &Js, count: &Js) -> Result<Js, EvalError> {
    let count = whole(count, "Text.dropEnd", "count")?;
    texts([text], |[text]| {
        let all = graphemes(&text);
        Ok(joined(&all[..all.len() - count.clamp(0, all.len() as i64) as usize]))
    })
}

/// Which end of the text a pad goes on.
#[derive(Clone, Copy)]
pub enum End {
    Start,
    End,
}

/// The text with `pad` repeated, and cut to fit, at one end until it is
/// `length` characters; one that long already, or an empty pad, leaves it.
pub fn pad(end: End, text: &Js, length: &Js, pad: &Js, limits: &Limits) -> Result<Js, EvalError> {
    let call = match end {
        End::Start => "Text.padStart",
        End::End => "Text.padEnd",
    };
    let wanted = whole(length, call, "length")?;
    texts([text, pad], |[text, pad]| {
        let (count, pad) = (self::length(&text) as i64, graphemes(&pad));
        if count >= wanted || pad.is_empty() {
            return Ok(Js::str(text.as_str()));
        }
        let needed = (wanted - count) as usize;
        let (whole_pads, part) = (needed / pad.len(), pad[..needed % pad.len()].concat());
        let one = pad.concat();
        within_limit(call, text.len() as u128 + one.len() as u128 * whole_pads as u128 + part.len() as u128, limits)?;
        let padding = one.repeat(whole_pads) + &part;
        Ok(Js::str(match end {
            End::Start => padding + &text,
            End::End => text + &padding,
        }))
    })
}

pub fn reverse(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| Ok(Js::str(text.graphemes(true).rev().collect::<String>())))
}

/// The first character and the rest, or absent for an empty text.
pub fn pop_grapheme(text: &Js) -> Result<Js, EvalError> {
    texts([text], |[text]| {
        let all = graphemes(&text);
        Ok(match all.split_first() {
            Some((first, rest)) => Js::array(vec![Js::str(*first), joined(rest)]),
            None => Js::Null,
        })
    })
}

/// A function that answers a list reads an absent text as an empty one, as
/// a list function reads an absent list.
pub fn to_graphemes(text: &Js) -> Js {
    Js::array(text_of(text).map_or_else(Vec::new, |text| graphemes(&text).into_iter().map(Js::str).collect()))
}

pub fn to_code_points(text: &Js) -> Js {
    Js::array(text_of(text).map_or_else(Vec::new, |text| text.chars().map(|c| Js::Number(f64::from(u32::from(c)))).collect()))
}

/// The text of a list of code points, or absent where one is no Unicode
/// scalar value (a half of a surrogate pair, a fraction, past U+10FFFF).
pub fn from_code_point(numbers: &Js) -> Js {
    let scalar = |member: &Js| match member {
        Js::Number(n) if n.fract() == 0.0 && (0.0..=f64::from(u32::from(char::MAX))).contains(n) => char::from_u32(*n as u32),
        _ => None,
    };
    crate::stdlib::members_of(numbers).iter().map(scalar).collect::<Option<String>>().map_or(Js::Null, Js::str)
}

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
    fn a_texts_length_property_and_a_split_into_characters_count_what_a_person_sees() {
        let property = |text: &str| plain(&crate::record::get(&Js::str(text), "length").unwrap());
        assert_eq!(property(FLAG), json!(1));
        assert_eq!(property(CAFE), json!(4));
        let split = |text: &str| plain(&apply_flat("split", &[Js::str(text), Js::str("")]).unwrap());
        assert_eq!(split(CAFE), json!(["C", "a", "f", ACCENT]));
        assert_eq!(split(FLAG), json!([FLAG]));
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
