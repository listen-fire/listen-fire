//! The built-in functions (lf-platform's packages/legacy-lang/expression/stdlib.ts and
//! the flat set in packages/movement-engine/services/movement_engine/expression.ts's
//! `applyMovementFunction`), argument for argument and quirk for quirk.
//!
//! What JavaScript's runtime knows — the zone database, WHATWG URLs,
//! Unicode normalisation — the members ask of `EnvServices`; the run's
//! pinned instant (`DATE.TODAY`'s now) comes with them in `Surroundings`.

use crate::env_services::{EnvServices, NormalForm};
use crate::eval::EvalError;
use crate::js::{self, Js, JsObject};
use crate::js_date;
use crate::js_regex::{Regex, RegexError};
use crate::list_builtins;
use crate::number;
use crate::text_builtins;
use crate::url_builtins;
use movement_parser::lowering::expression::{FilterOperator, OrderDirection, SortCompare};

/// The 17 flat built-ins `applyMovementFunction` runs (`coalesce` is the
/// evaluator's, being branch selection), and the namespaced members.
pub const FLAT: [&str; 17] = [
    "isnull", "coalesce", "trim", "lower", "upper", "length", "abs", "round", "floor", "ceil", "tostring", "tonumber",
    "multi", "split", "date", "datetime", "number",
];

/// The other flat names the standard library answers (`lookupBuiltin`):
/// the aggregations, `AI`, `CONCAT`, `AT`, `SORT`, `FILE`, `READ`, `CHUNKS`,
/// `EXISTS` and the rest the expression grammar reads as forms of its own,
/// and the built-ins that run as calls (the collection ops, `MEMBERS`,
/// `extract`). With `FLAT`, every flat built-in there is: held to the
/// TypeScript's list by lf-platform's apps/api rust_builtin_names.unit.test.ts.
pub const FORMS: [&str; 43] = [
    "map", "filter", "reduce", "groupby", "keyby", "members", "extract", "extractone", "file", "read", "chunks", "ai", "llm_agg", "kg_exists",
    "kg_value", "extract_value", "first", "last", "only", "count", "sum", "avg", "min", "max", "join", "collect", "at", "sort", "concat", "exists",
    "indexmap", "indexfold", "map2", "mapfold", "reduceright", "folduntil", "scan", "takewhile", "dropwhile", "splitwhile", "chunk", "flatmap", "range",
];

/// Whether `name` (in any letter case) is a flat built-in (`lookupBuiltin`).
pub fn is_flat_builtin(name: &str) -> bool {
    let folded = crate::js::to_lower_case(name);
    FLAT.contains(&folded.as_str()) || FORMS.contains(&folded.as_str())
}

/// Whether `name` is a built-in's, flat or namespaced (`fail`'s `error`
/// too): anything else a program calls is a plugin. A listen's plan names a
/// plugin by its catalog key, which the checker holds to no built-in's name,
/// so the judge tells a host call from a built-in by this alone.
pub fn is_builtin(name: &str) -> bool {
    let folded = crate::js::to_lower_case(name);
    is_flat_builtin(name) || is_namespaced(&folded) || folded == "error"
}

/// Whether `id` is a namespaced member's: the lowered id of a function of
/// one of the vocabulary's families, the list the lowering reads to accept
/// the call, so a function added there is a built-in here with no second
/// list to keep. Each has an arm in `apply_namespaced` (held there by a test).
pub fn is_namespaced(id: &str) -> bool {
    movement_parser::lowering::vocabulary::vocabulary().families.iter().any(|family| family.functions.iter().any(|f| f.id == id))
}

/// Which argument a member reads specially: `TEXT.PAIRS`'s record, and
/// `TEXT.SERIALISE`'s whole value.
pub fn record_arg(id: &str) -> Option<usize> {
    (id == "text.pairs").then_some(0)
}

pub fn whole_value_arg(id: &str) -> Option<usize> {
    (id == "text.serialise").then_some(0)
}

/// What a member reads beyond its arguments: the environment's services and
/// the run's pinned instant (milliseconds), which only `DATE.TODAY` reads. A
/// date-time text with no offset is UTC. The host's limits are what a
/// function that can build a long answer holds it to before it builds.
#[derive(Clone, Copy)]
pub struct Surroundings<'a> {
    pub services: &'a dyn EnvServices,
    pub now: Option<f64>,
    pub limits: crate::limits::Limits,
}

fn arg(args: &[Js], i: usize) -> Js {
    args.get(i).cloned().unwrap_or(Js::Undefined)
}

/// `applyMovementFunction`.
pub fn apply_flat(id: &str, args: &[Js]) -> Result<Js, EvalError> {
    let a = arg(args, 0);
    let text_or_null = |f: fn(&str) -> String| if a.is_nullish() { Js::Null } else { Js::str(f(&a.to_js_string())) };
    Ok(match id {
        "isnull" => Js::Bool(a.is_nullish()),
        "trim" => text_or_null(|s| js::trim(s).to_string()),
        // Rust's case mappings are Unicode's, with JavaScript's special
        // casings (ß → SS, the final sigma).
        "lower" => text_or_null(js::to_lower_case),
        "upper" => text_or_null(js::to_upper_case),
        "length" => match &a {
            Js::Undefined | Js::Null => Js::Number(0.0),
            Js::Array(list) => Js::Number(list.items().len() as f64),
            // What a person sees as one character (the owner's ruling, 2026-12-26): a flag is one.
            other => Js::Number(text_builtins::length(&other.to_js_string()) as f64),
        },
        "abs" => Js::Number(a.to_number().abs()),
        "round" => Js::Number(a.to_number().round()),
        "floor" => Js::Number(a.to_number().floor()),
        "ceil" => Js::Number(a.to_number().ceil()),
        "tostring" => if a.is_nullish() { Js::Null } else { Js::str(a.to_js_string()) },
        "tonumber" => {
            let n = a.to_number();
            // An empty text is no number (JavaScript's `Number("")` is 0).
            let empty = matches!(&a, Js::String(text) if js::trim(text.as_str()).is_empty());
            if n.is_nan() || empty { Js::Null } else { Js::Number(n) }
        }
        "date" => coerce_to_date(&a).map_or(Js::Null, Js::str),
        "datetime" => coerce_to_datetime(&a).map_or(Js::Null, |(iso, _)| Js::str(iso)),
        "number" => coerce_to_number(&a).map_or(Js::Null, Js::Number),
        "multi" => {
            let mut flat = Vec::new();
            for v in args {
                match v {
                    Js::Undefined | Js::Null => {}
                    Js::Array(list) => flat.extend(list.items().iter().filter(|x| !x.is_nullish()).cloned()),
                    other => flat.push(other.clone()),
                }
            }
            Js::array(flat)
        }
        "split" => {
            if a.is_nullish() {
                return Ok(Js::array(vec![]));
            }
            let separator = arg(args, 1);
            let separator = if separator.is_nullish() { ",".to_string() } else { separator.to_js_string() };
            let text = a.to_js_string();
            // `split("")` parts the text into what a person sees as its characters, a flag whole.
            let parts: Vec<String> = if separator.is_empty() {
                text_builtins::graphemes(&text).into_iter().map(String::from).collect()
            } else {
                text.split(separator.as_str()).map(String::from).collect()
            };
            Js::array(parts.iter().map(|p| js::trim(p)).filter(|p| !p.is_empty()).map(Js::str).collect())
        }
        other => return Err(EvalError::engine("MOVENG_RUNTIME", format!("unknown built-in function: {other}"))),
    })
}

/// One namespaced member.
pub fn apply_namespaced(id: &str, args: &[Js], around: Surroundings<'_>) -> Result<Js, EvalError> {
    let a = arg(args, 0);
    let b = arg(args, 1);
    match id {
        "currency.get_number_from_figure" => Ok(figure_number(&a)),
        "currency.get_code_from_figure" => Ok(figure_code(&a)),
        "currency.format_figure" => Ok(format_figure(&a, &b)),
        "date.parse" => Ok(read_date_parts(&a).map_or(Js::Null, |p| Js::str(iso_date(p)))),
        "date.add_days" => date_add_days(&a, &b),
        "date.days_between" => Ok(date_days_between(&a, &b)),
        "date.format" => Ok(date_format(&a, &b)),
        "date.format_iso" => Ok(date_format_iso(&a).map_or(Js::Null, |(iso, _)| Js::str(iso))),
        "date.today" => date_today(&a, around),
        "datetime.at" => datetime_at(args, around.services),
        "date.earliest" | "datetime.earliest" => Ok(date_extreme(&a, false)),
        "date.latest" | "datetime.latest" => Ok(date_extreme(&a, true)),
        "text.regex_extract" => text_regex_extract(args),
        "text.slug" => text_slug(&a, around.services),
        "text.pairs" => Ok(text_pairs(&a, &b)),
        "text.serialise" => text_serialise(&a, &b),
        "text.starts_with" => Ok(text_builtins::starts_with(&a, &b)),
        "text.ends_with" => Ok(text_builtins::ends_with(&a, &b)),
        "text.replace_all" => text_builtins::replace_all(&a, &b, &arg(args, 2)),
        "text.trim_start" => text_builtins::trim_start(&a),
        "text.trim_end" => text_builtins::trim_end(&a),
        "text.remove_prefix" => text_builtins::remove_prefix(&a, &b),
        "text.remove_suffix" => text_builtins::remove_suffix(&a, &b),
        "text.crop" => text_builtins::crop(&a, &b),
        "text.split_once" => text_builtins::split_once(&a, &b),
        "text.repeat" => text_builtins::repeat(&a, &b, &around.limits),
        "text.capitalise" => text_builtins::capitalise(&a),
        "text.first" => text_builtins::first(&a),
        "text.last" => text_builtins::last(&a),
        "text.slice" => text_builtins::slice(&a, &b, &arg(args, 2)),
        "text.drop_start" => text_builtins::drop_start(&a, &b),
        "text.drop_end" => text_builtins::drop_end(&a, &b),
        "text.pad_start" => text_builtins::pad(text_builtins::End::Start, &a, &b, &arg(args, 2), &around.limits),
        "text.pad_end" => text_builtins::pad(text_builtins::End::End, &a, &b, &arg(args, 2), &around.limits),
        "text.reverse" => text_builtins::reverse(&a),
        "text.pop_grapheme" => text_builtins::pop_grapheme(&a),
        "text.to_graphemes" => Ok(text_builtins::to_graphemes(&a)),
        "text.to_code_points" => Ok(text_builtins::to_code_points(&a)),
        "text.from_code_point" => Ok(text_builtins::from_code_point(&a)),
        "url.host" => url_host(&a),
        "url.parse" => Ok(url_builtins::parse(&a)),
        "url.to_text" => url_builtins::to_text(&a),
        "url.origin" => Ok(url_builtins::origin(&a)),
        "url.merge" => Ok(url_builtins::merge(&a, &b)),
        "url.path_segments" => Ok(url_builtins::path_segments(&a)),
        "url.parse_query" => Ok(url_builtins::parse_query(&a)),
        "url.query_to_text" => url_builtins::query_to_text(&a),
        "url.percent_encode" => Ok(url_builtins::percent_encode(&a)),
        "url.percent_decode" => Ok(url_builtins::percent_decode(&a)),
        "number.format" => Ok(number_format(&a, &b)),
        "number.sum" => Ok(number_fold(NumberFold::Sum, &a)),
        "number.average" => Ok(number_fold(NumberFold::Average, &a)),
        "number.smallest" => Ok(number_fold(NumberFold::Smallest, &a)),
        "number.largest" => Ok(number_fold(NumberFold::Largest, &a)),
        "number.to_precision" => Ok(to_precision(&a, &b)),
        "number.pow" => Ok(number::pow(&a, &b)),
        "number.max" => Ok(number::max(&a, &b)),
        "number.min" => Ok(number::min(&a, &b)),
        "number.modulo" => Ok(number::modulo(&a, &b)),
        "number.trunc" => Ok(number::trunc(&a)),
        "number.sqrt" => Ok(number::sqrt(&a)),
        "number.exp" => Ok(number::exp(&a)),
        "number.log" => Ok(number::log(&a)),
        "number.product" => Ok(number::product(&members_of(&a))),
        "number.loosely_equals" => Ok(number::loosely_equals(&a, &b, &arg(args, 2))),
        "number.to_base_text" => Ok(number::to_base_text(&a, &b)),
        "number.base_parse" => Ok(number::base_parse(&a, &b)),
        "number.bitwise_and" => Ok(number::bitwise(number::Bits::And, &a, &b)),
        "number.bitwise_or" => Ok(number::bitwise(number::Bits::Or, &a, &b)),
        "number.bitwise_exclusive_or" => Ok(number::bitwise(number::Bits::ExclusiveOr, &a, &b)),
        "number.bitwise_not" => Ok(number::bitwise_not(&a)),
        "number.bitwise_shift_left" => Ok(number::shift(number::Shift::Left, &a, &b)),
        "number.bitwise_shift_right" => Ok(number::shift(number::Shift::Right, &a, &b)),
        "number.sort" => Ok(typed_sort(SortCompare::Number, &a, &b)),
        "text.sort" => Ok(typed_sort(SortCompare::Text, &a, &b)),
        "date.sort" => Ok(typed_sort(SortCompare::Date, &a, &b)),
        "datetime.sort" => Ok(typed_sort(SortCompare::Datetime, &a, &b)),
        // Each conversion is the evaluation the older call ran: `Text.from`
        // of a number or a boolean, `DateTime.from`, `Date.from` and
        // `Date.format` of a date and time. A number is written as
        // interpolation writes it; another type a module handed back is read
        // as `+` reads an operand, or as `!!x`.
        "number.to_text" => Ok(if a.is_nullish() { Js::Null } else { Js::str(js::number_to_string(a.to_number())) }),
        "boolean.to_text" => Ok(if a.is_nullish() { Js::Null } else { Js::str(Js::Bool(a.truthy()).to_js_string()) }),
        "datetime.parse" => apply_flat("datetime", args),
        "datetime.to_date" => apply_flat("date", args),
        "datetime.format" => Ok(date_format(&a, &b)),
        "list.distinct" => list_distinct(&a),
        "list.take" => list_builtins::take(&a, &b),
        "list.drop" => list_builtins::drop(&a, &b),
        "list.rest" => list_builtins::rest(&a),
        "list.reverse" => list_builtins::reverse(&a),
        "list.split" => list_builtins::split(&a, &b),
        "list.zip" => list_builtins::zip(&a, &b),
        "list.strict_zip" => list_builtins::strict_zip(&a, &b),
        "list.unzip" => list_builtins::unzip(&a),
        "list.transpose" => list_builtins::transpose(&a),
        "list.interleave" => list_builtins::interleave(&a),
        "list.intersperse" => list_builtins::intersperse(&a, &b),
        "list.window" => list_builtins::window(&a, &b),
        "list.window_by2" => list_builtins::window_by2(&a),
        "list.sized_chunk" => list_builtins::sized_chunk(&a, &b),
        "list.repeat" => list_builtins::repeat(&a, &b, &around.limits),
        "list.combinations" => list_builtins::combinations(&a, &b, &around.limits),
        "list.combination_pairs" => list_builtins::combination_pairs(&a, &around.limits),
        "list.permutations" => list_builtins::permutations(&a, &around.limits),
        "list.flat" => list_builtins::flat(&a),
        "list.key_find" => list_builtins::key_find(&a, &b),
        "list.key_filter" => list_builtins::key_filter(&a, &b),
        "list.key_pop" => list_builtins::key_pop(&a, &b),
        "list.key_set" => list_builtins::key_set(&a, &b, &arg(args, 2)),
        // A run draws through its reader (crate::eval); here nothing draws.
        "number.random" | "list.shuffle" | "list.sample" => crate::random::call(id, args, None).map(|drawn| drawn.value),
        "dict.keys" | "dict.values" | "dict.entries" => dict_view(id, &a),
        other => Err(EvalError::engine("MOVENG_RUNTIME", format!("unknown built-in function: {other}"))),
    }
}

/// `Number.toPrecision(x, places)`, Gleam's `float.to_precision`: the number
/// times ten to the places, rounded half away from zero, divided back (a
/// negative `places` divides first and multiplies after). So 1.005 to two
/// places is 1, as the binary value is below 1.005. `x` is read as
/// `Number.round` reads it; a `places` that is absent or no finite number,
/// or an `x` that is absent or reads as no number, is absent. Where the scale
/// (or `x` times it) is past what a number holds, there is nothing to round
/// at that scale: places finer than `x` holds leave it as it is, and places
/// coarser than any number answer 0; a rounding that would pass the largest
/// number leaves it as it is too.
fn to_precision(x: &Js, places: &Js) -> Js {
    if x.is_nullish() || places.is_nullish() {
        return Js::Null;
    }
    let (x, places) = (x.to_number(), places.to_number());
    if x.is_nan() || !places.is_finite() {
        return Js::Null;
    }
    let places = places.trunc();
    let answer = if places >= 0.0 {
        let scale = 10f64.powf(places);
        if !(x * scale).is_finite() {
            return Js::Number(x);
        }
        (x * scale).round() / scale
    } else {
        let scale = 10f64.powf(-places);
        if !scale.is_finite() {
            return Js::Number(0.0);
        }
        (x / scale).round() * scale
    };
    // Rounding up at a scale near the largest number can pass it
    // (1.7e308 to -308 places is 2e308): there is nothing to round there.
    if x.is_finite() && !answer.is_finite() {
        return Js::Number(x);
    }
    if answer.is_nan() { Js::Null } else { Js::Number(answer) }
}

// ── NUMBER folds ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum NumberFold {
    Sum,
    Average,
    Smallest,
    Largest,
}

/// `Number.sum`, `average`, `smallest`, `largest`. An absent member is
/// skipped, so the average divides by the members present, and a list with
/// none present is the empty list's answer (0 for the sum, absent for the
/// rest). A member of another type (only a module that hands back other
/// than it declared can make one) is read as `+` reads its operand
/// (`Js::to_number`: `"5"` is 5, `true` 1, a record no number); a member that
/// reads as no number makes the answer absent. Nothing is no members, and
/// anything not a list is one.
fn number_fold(fold: NumberFold, list: &Js) -> Js {
    let members = members_of(list);
    let numbers: Vec<f64> = members.iter().filter(|m| !m.is_nullish()).map(Js::to_number).collect();
    // From 0, as JavaScript's sum starts: Rust's `Sum` starts at -0.
    let sum = |numbers: &[f64]| numbers.iter().fold(0.0, |acc, n| acc + n);
    let answer = match fold {
        NumberFold::Sum => sum(&numbers),
        _ if numbers.is_empty() => return Js::Null,
        NumberFold::Average => sum(&numbers) / numbers.len() as f64,
        NumberFold::Smallest => math_min(numbers.into_iter()),
        NumberFold::Largest => math_max(numbers.into_iter()),
    };
    if answer.is_nan() { Js::Null } else { Js::Number(answer) }
}

/// `Math.min(...numbers)` over at least one: NaN if any is, and -0 below 0.
fn math_min(numbers: impl Iterator<Item = f64>) -> f64 {
    let mut least = f64::INFINITY;
    for n in numbers {
        if n.is_nan() {
            return f64::NAN;
        }
        if n < least || (n == 0.0 && least == 0.0 && n.is_sign_negative()) {
            least = n;
        }
    }
    least
}

/// `Math.max(...numbers)` over at least one: NaN if any is, and 0 above -0.
fn math_max(numbers: impl Iterator<Item = f64>) -> f64 {
    let mut most = f64::NEG_INFINITY;
    for n in numbers {
        if n.is_nan() {
            return f64::NAN;
        }
        if n > most || (n == 0.0 && most == 0.0 && most.is_sign_negative()) {
            most = n;
        }
    }
    most
}

/// What a function of a list reads as its members: nothing is none, and
/// anything not a list is one.
pub(crate) fn members_of(list: &Js) -> Vec<Js> {
    match list {
        Js::Undefined | Js::Null => Vec::new(),
        Js::Array(members) => members.items().clone(),
        other => vec![other.clone()],
    }
}

/// `Number.sort`, `Text.sort`, `Date.sort` and `DateTime.sort` with no
/// function key: the members, as they were held, in the order
/// `order_limit::compare_as` gives them, the other way when `order` is
/// `"desc"`; a member with nothing to rank (absent, or one that reads as no
/// number or no date) last either way, and ties in the order they came.
fn typed_sort(kind: SortCompare, list: &Js, order: &Js) -> Js {
    let members = members_of(list);
    let direction = if matches!(order, Js::String(o) if o == "desc") { OrderDirection::Desc } else { OrderDirection::Asc };
    let order = crate::order_limit::sort_by_order_key_as(kind, &members, Some(direction));
    Js::array(order.into_iter().map(|i| members[i].clone()).collect())
}

/// `Date.earliest`, `Date.latest` and their `DateTime` twins: the member
/// at the earliest or latest instant, as it was held (not written out
/// again), read as `Date.sort` reads it (`order_limit::member_instant`). An
/// absent member, or one that reads as no date (a boolean too), is skipped,
/// as `Date.sort` puts it last; a list with none left is absent. Of two at the same
/// instant, the first, as a stable sort keeps it first. Nothing is no
/// members, and anything not a list is one.
fn date_extreme(list: &Js, latest: bool) -> Js {
    let mut best: Option<(f64, Js)> = None;
    for member in members_of(list) {
        let Some(at) = crate::order_limit::member_instant(&member) else { continue };
        let better = best.as_ref().is_none_or(|(held, _)| if latest { at > *held } else { at < *held });
        if better {
            best = Some((at, member));
        }
    }
    best.map_or(Js::Null, |(_, member)| member)
}

// ── LIST, DICT ───────────────────────────────────────────────────────────────

/// `List.distinct`: each member once, where it first appears, two members
/// the same when `==` says so (the checker hands it plain values; a record
/// would compare by its identity, as `==` compares one). Nothing is no members.
fn list_distinct(list: &Js) -> Result<Js, EvalError> {
    let members = match list {
        Js::Undefined | Js::Null => return Ok(Js::array(vec![])),
        Js::Array(members) => members.items().clone(),
        other => return Err(EvalError::engine("MOVENG_RUNTIME", format!("List.distinct takes a list, and this is {} — the checker should have caught this", other.type_of()))),
    };
    let mut kept: Vec<Js> = Vec::new();
    for member in members {
        let mut seen = false;
        for earlier in &kept {
            let same = match crate::record::compare_records(earlier, FilterOperator::Eq, &member)? {
                Some(same) => same,
                None => crate::filter::compare_values(earlier, FilterOperator::Eq, &member)?,
            };
            if same {
                seen = true;
                break;
            }
        }
        if !seen {
            kept.push(member);
        }
    }
    Ok(Js::array(kept))
}

/// `Dict.keys`, `Dict.values`, `Dict.entries` (each `{ key, value }`). The
/// checker types the list as one in no order; it comes back in the order the
/// dict was filled, which no program may rely on. Nothing is no entries.
fn dict_view(id: &str, dict: &Js) -> Result<Js, EvalError> {
    let entries = match dict {
        Js::Undefined | Js::Null => return Ok(Js::array(vec![])),
        Js::Object(dict) => dict.entries().to_vec(),
        other => return Err(EvalError::engine("MOVENG_RUNTIME", format!("{id} takes a dict, and this is {} — the checker should have caught this", other.type_of()))),
    };
    Ok(Js::array(
        entries
            .into_iter()
            .map(|(key, value)| match id {
                "dict.keys" => Js::str(key),
                "dict.values" => value,
                _ => {
                    let mut entry = JsObject::new();
                    entry.set("key".to_string(), Js::str(key));
                    entry.set("value".to_string(), value);
                    Js::object(entry)
                }
            })
            .collect(),
    ))
}

// ── CURRENCY ─────────────────────────────────────────────────────────────────

const CURRENCY_SYMBOLS: [(&str, &str); 5] = [("£", "GBP"), ("€", "EUR"), ("¥", "JPY"), ("₹", "INR"), ("$", "USD")];

const CURRENCY_CODES: [&str; 23] = [
    "USD", "GBP", "EUR", "JPY", "CNY", "CHF", "CAD", "AUD", "NZD", "SEK", "NOK", "DKK", "INR", "SGD", "HKD", "KRW", "BRL",
    "MXN", "ZAR", "PLN", "AED", "ILS", "TRY",
];

/// `MAGNITUDE_SUFFIXES[suffix] ?? 1`, prototype and all: the table is an
/// object literal, so `constructor` finds `Object` and multiplies to NaN.
fn magnitude(suffix: &str) -> f64 {
    match suffix {
        "k" | "thousand" => 1e3,
        "m" | "mm" | "mn" | "million" => 1e6,
        "b" | "bn" | "billion" => 1e9,
        "t" | "tn" | "trillion" => 1e12,
        "constructor" => f64::NAN,
        _ => 1.0,
    }
}

/// `/(\d[\d,]*(?:\.\d+)?)\s*([A-Za-z]+)?/.exec(text)`: the number's text and
/// the word stuck to it.
fn figure_match(text: &str) -> Option<(String, Option<String>)> {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.iter().position(char::is_ascii_digit)?;
    let mut at = start + 1;
    while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == ',') {
        at += 1;
    }
    if chars.get(at) == Some(&'.') && chars.get(at + 1).is_some_and(char::is_ascii_digit) {
        at += 1;
        while at < chars.len() && chars[at].is_ascii_digit() {
            at += 1;
        }
    }
    let number: String = chars[start..at].iter().collect();
    while at < chars.len() && char::is_whitespace(chars[at]) {
        at += 1;
    }
    let word_end = chars[at..].iter().position(|c| !c.is_ascii_alphabetic()).map_or(chars.len(), |n| at + n);
    let word = (word_end > at).then(|| chars[at..word_end].iter().collect());
    Some((number, word))
}

fn figure_number(figure: &Js) -> Js {
    match figure {
        Js::Undefined | Js::Null => Js::Null,
        Js::Number(_) => figure.clone(),
        other => {
            let Some((number, suffix)) = figure_match(&other.to_js_string()) else { return Js::Null };
            let base = js::string_to_number(&number.replace(',', ""));
            if !base.is_finite() {
                return Js::Null;
            }
            Js::Number(base * suffix.map_or(1.0, |s| magnitude(&js::to_lower_case(&s))))
        }
    }
}

fn figure_code(figure: &Js) -> Js {
    if figure.is_nullish() {
        return Js::Null;
    }
    let text = figure.to_js_string();
    for (symbol, code) in CURRENCY_SYMBOLS {
        if text.contains(symbol) {
            return Js::str(code);
        }
    }
    // `text.match(/[A-Za-z]{3}/g)`: three letters at a time, left to right.
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i + 3 <= chars.len() {
        if chars[i..i + 3].iter().all(char::is_ascii_alphabetic) {
            let word: String = chars[i..i + 3].iter().collect::<String>().to_ascii_uppercase();
            if CURRENCY_CODES.contains(&word.as_str()) {
                return Js::str(word);
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    Js::Null
}

const COMPACT_TIERS: [(f64, &str); 4] = [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")];

fn compact_magnitude(abs: f64) -> String {
    let Some((threshold, suffix)) = COMPACT_TIERS.iter().find(|(t, _)| abs >= *t) else {
        return js::number_to_string(abs);
    };
    let scaled = ((abs / threshold) * 10.0).round() / 10.0;
    let digits = if js::is_integer(scaled) { js::number_to_string(scaled) } else { js::to_fixed(scaled, 1) };
    format!("{digits}{suffix}")
}

/// `\B(?=(\d{3})+(?!\d))` → `,`: a comma wherever a run of digits whose
/// length is a multiple of three runs to the end of the digits, and the
/// position is not a word boundary.
fn group_thousands(int: &str) -> String {
    let chars: Vec<char> = int.chars().collect();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 {
            let boundary = word(chars[i - 1]) != word(c);
            let run = chars[i..].iter().take_while(|d| d.is_ascii_digit()).count();
            if !boundary && run >= 3 && run % 3 == 0 {
                out.push(',');
            }
        }
        out.push(c);
    }
    out
}

fn grouped_magnitude(abs: f64) -> String {
    let rounded = (abs * 100.0).round() / 100.0;
    let text = js::number_to_string(rounded);
    match text.split_once('.') {
        Some((int, frac)) => format!("{}.{frac}", group_thousands(int)),
        None => group_thousands(&text),
    }
}

/// `coerceToNumber`: a finite number, or null.
pub fn coerce_to_number(value: &Js) -> Option<f64> {
    match value {
        Js::Undefined | Js::Null => None,
        Js::Number(n) => n.is_finite().then_some(*n),
        other => {
            let text = other.to_js_string();
            let trimmed = js::trim(&text);
            let n = js::string_to_number(trimmed);
            (n.is_finite() && !trimmed.is_empty()).then_some(n)
        }
    }
}

fn number_format(value: &Js, style: &Js) -> Js {
    let Some(n) = coerce_to_number(value) else { return Js::Null };
    let sign = if n < 0.0 { "-" } else { "" };
    match style {
        Js::String(s) if s == "compact" => Js::str(format!("{sign}{}", compact_magnitude(n.abs()))),
        Js::String(s) if s == "grouped" => Js::str(format!("{sign}{}", grouped_magnitude(n.abs()))),
        _ => Js::Null,
    }
}

fn format_figure(value: &Js, code: &Js) -> Js {
    let Some(n) = coerce_to_number(value) else { return Js::Null };
    let sign = if n < 0.0 { "-" } else { "" };
    let amount = compact_magnitude(n.abs());
    let code = if code.is_nullish() { String::new() } else { js::to_upper_case(js::trim(&code.to_js_string())) };
    if code.is_empty() {
        return Js::str(format!("{sign}{amount}"));
    }
    if let Some((symbol, _)) = CURRENCY_SYMBOLS.iter().find(|(_, c)| *c == code) {
        return Js::str(format!("{sign}{symbol}{amount}"));
    }
    if CURRENCY_CODES.contains(&code.as_str()) {
        return Js::str(format!("{sign}{amount} {code}"));
    }
    Js::str(format!("{sign}{amount}"))
}

// ── DATE ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DateParts {
    y: i64,
    m: i64,
    d: i64,
}

fn month_number(name: &str) -> Option<i64> {
    Some(match name.to_ascii_lowercase().as_str() {
        "jan" | "january" => 1,
        "feb" | "february" => 2,
        "mar" | "march" => 3,
        "apr" | "april" => 4,
        "may" => 5,
        "jun" | "june" => 6,
        "jul" | "july" => 7,
        "aug" | "august" => 8,
        "sep" | "sept" | "september" => 9,
        "oct" | "october" => 10,
        "nov" | "november" => 11,
        "dec" | "december" => 12,
        // `MONTH_NAMES.constructor` is `Object`: found, and not a month, so
        // `validParts` refuses it exactly as it refuses no month at all.
        _ => return None,
    })
}

/// `validParts`: the round trip through `Date.UTC`. A year below 100 fails
/// it, because `Date.UTC` reads 0–99 as 1900–1999.
fn valid_parts(y: i64, m: i64, d: i64) -> Option<DateParts> {
    ((100..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= js_date::days_in_month(y, m))
        .then_some(DateParts { y, m, d })
}

fn iso_date(p: DateParts) -> String {
    format!("{}-{:02}-{:02}", p.y, p.m, p.d)
}

/// A run of ASCII digits at `at`, its value and where it ends.
fn digits_at(c: &[char], at: usize) -> (usize, i64) {
    let len = c[at.min(c.len())..].iter().take_while(|d| d.is_ascii_digit()).count();
    let value = c[at..at + len].iter().fold(0i64, |acc, d| acc.saturating_mul(10).saturating_add(i64::from(*d as u8 - b'0')));
    (at + len, value)
}

fn spaces_at(c: &[char], at: usize) -> usize {
    at + c[at.min(c.len())..].iter().take_while(|&&ch| char::is_whitespace(ch)).count()
}

fn letters_at(c: &[char], at: usize) -> usize {
    at + c[at.min(c.len())..].iter().take_while(|ch| ch.is_ascii_alphabetic()).count()
}

/// `(?:st|nd|rd|th)?` then `\s+`... as the regex backtracks: the suffix is
/// taken only where whitespace follows it.
fn ordinal_suffix(c: &[char], at: usize) -> usize {
    let two: String = c.get(at..at + 2).map(|s| s.iter().collect()).unwrap_or_default();
    if matches!(two.as_str(), "st" | "nd" | "rd" | "th") { at + 2 } else { at }
}

/// `readDateParts`: ISO, `2026/03/12`, `12 March 2026`, `March 12, 2026`.
fn read_date_parts(value: &Js) -> Option<DateParts> {
    if value.is_nullish() {
        return None;
    }
    let text = value.to_js_string();
    let c: Vec<char> = js::trim(&text).chars().collect();
    // ^(\d{4})-(\d{1,2})-(\d{1,2})(?:[T\s].*)?$  (`.` stops at a line end)
    // ^(\d{4})\/(\d{1,2})\/(\d{1,2})$
    for separator in ['-', '/'] {
        let (at, y) = digits_at(&c, 0);
        if at != 4 || c.get(4) != Some(&separator) {
            continue;
        }
        let (at, m) = digits_at(&c, 5);
        if !(6..=7).contains(&at) || c.get(at) != Some(&separator) {
            continue;
        }
        let (end, d) = digits_at(&c, at + 1);
        if !(1..=2).contains(&(end - at - 1)) {
            continue;
        }
        let rest = &c[end..];
        // A `t` parts a date from its time as `T` does, but only before a
        // time that reads (`2026-03-12t10:00`): before words it is no date.
        let lower_t_time = || rest[0] == 't' && js_date::parse(&c.iter().collect::<String>()).is_some();
        let tail_ok = rest.is_empty()
            || (separator == '-'
                && (rest[0] == 'T' || char::is_whitespace(rest[0]) || lower_t_time())
                && !rest[1..].iter().any(|&ch| matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')));
        if tail_ok {
            return valid_parts(y, m, d);
        }
    }
    // ^(\d{1,2})(?:st|nd|rd|th)?\s+([A-Za-z]+),?\s+(\d{4})$
    let (at, day) = digits_at(&c, 0);
    if (1..=2).contains(&at) {
        let after_suffix = ordinal_suffix(&c, at);
        for from in [after_suffix, at] {
            let spaced = spaces_at(&c, from);
            if spaced == from {
                continue;
            }
            let word_end = letters_at(&c, spaced);
            if word_end == spaced {
                continue;
            }
            if let Some(year) = year_tail(&c, word_end) {
                let month: String = c[spaced..word_end].iter().collect();
                return month_number(&month).and_then(|m| valid_parts(year, m, day));
            }
        }
    }
    // ^([A-Za-z]+)\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})$
    let word_end = letters_at(&c, 0);
    if word_end > 0 {
        let spaced = spaces_at(&c, word_end);
        let (at, day) = digits_at(&c, spaced);
        if spaced > word_end && (1..=2).contains(&(at - spaced)) {
            for from in [ordinal_suffix(&c, at), at] {
                if let Some(year) = year_tail(&c, from) {
                    let month: String = c[..word_end].iter().collect();
                    return month_number(&month).and_then(|m| valid_parts(year, m, day));
                }
            }
        }
    }
    None
}

/// `,?\s+(\d{4})$` from `at`.
fn year_tail(c: &[char], at: usize) -> Option<i64> {
    let at = if c.get(at) == Some(&',') { at + 1 } else { at };
    let spaced = spaces_at(c, at);
    if spaced == at {
        return None;
    }
    let (end, year) = digits_at(c, spaced);
    (end - spaced == 4 && end == c.len()).then_some(year)
}

/// `dateFormatIso`: any readable date, timestamp or epoch as an ISO
/// instant, with its milliseconds. A text that starts as an ISO date-time
/// is read as the folds, sorts and comparisons read one (`js_date::parse`),
/// UTC when it names no offset: the date and the time parted by `T`, `t` or
/// one space, as RFC 3339 allows. A `T` or `t` before a time that does not
/// read is no date; a space before one is text with a date in it, read as
/// its date.
fn date_format_iso(value: &Js) -> Option<(String, f64)> {
    let instant = |ms: f64| (js_date::to_iso_string(ms), ms);
    match value {
        Js::Undefined | Js::Null => None,
        Js::Number(n) => js_date::time_clip(*n).map(instant),
        other => {
            let text = other.to_js_string();
            let s = js::trim(&text);
            match date_time_separator(s) {
                Some(b'T' | b't') => js_date::parse(s).map(instant),
                Some(_) => js_date::parse(s).or_else(|| date_alone(s)).map(instant),
                None => date_alone(s).map(instant),
            }
        }
    }
}

/// The byte after a text's leading `YYYY-MM-DD` when it is one that may
/// part the date from a time (`T`, `t` or a space).
fn date_time_separator(s: &str) -> Option<u8> {
    let b = s.as_bytes();
    let dated = b.len() > 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit);
    (dated && matches!(b[10], b'T' | b't' | b' ')).then(|| b[10])
}

/// Midnight UTC of the date a text reads as (`read_date_parts`).
fn date_alone(s: &str) -> Option<f64> {
    read_date_parts(&Js::str(s)).map(|p| js_date::utc_midnight(p.y, p.m, p.d))
}

pub fn coerce_to_datetime(value: &Js) -> Option<(String, f64)> {
    date_format_iso(value)
}

pub fn coerce_to_date(value: &Js) -> Option<String> {
    coerce_to_datetime(value).map(|(iso, _)| iso.chars().take(10).collect())
}

fn date_add_days(date: &Js, days: &Js) -> Result<Js, EvalError> {
    let Some(parts) = read_date_parts(date) else { return Ok(Js::Null) };
    let days = days.to_number();
    if !days.is_finite() {
        return Ok(Js::Null);
    }
    let epoch = js_date::utc_midnight(parts.y, parts.m, parts.d) + days.trunc() * js_date::MS_PER_DAY;
    match js_date::time_clip(epoch) {
        Some(ms) => Ok(Js::String(js_date::to_iso_string(ms).chars().take(10).collect())),
        None => Err(EvalError::Thrown { class: crate::eval::ErrorClass::RangeError, message: "Invalid time value".into() }),
    }
}

/// `DATE.DAYS_BETWEEN(from, to)`: whole calendar days, `to` less `from`.
/// Each is read as `DATE.ADD_DAYS` reads its date: the calendar date written
/// at its start, any time of day and offset after it dropped, so the two
/// always agree. Nothing in either, or text that reads as no date, is
/// nothing out; the checker types the count as maybe absent whenever that
/// can happen.
fn date_days_between(from: &Js, to: &Js) -> Js {
    let day = |value: &Js| read_date_parts(value).map(|p| js_date::utc_midnight(p.y, p.m, p.d) / js_date::MS_PER_DAY);
    match (day(from), day(to)) {
        (Some(from), Some(to)) => Js::Number(to - from),
        _ => Js::Null,
    }
}

const DATE_FORMAT_TOKENS: [&str; 16] =
    ["YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "D", "dddd", "ddd", "HH", "H", "mm", "m", "ss", "s"];
const MONTH_FULL: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAY_FULL: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

enum Piece {
    Token(String),
    Literal(String),
}

/// `readDateFormat`: letter runs split where the letter changes, each a
/// token; everything else literal. `None` when a run is not a token.
fn read_date_format(pattern: &str) -> Option<Vec<Piece>> {
    let mut pieces = Vec::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let letters = chars[i].is_ascii_alphabetic();
        let end = chars[i..].iter().position(|c| c.is_ascii_alphabetic() != letters).map_or(chars.len(), |n| i + n);
        if !letters {
            pieces.push(Piece::Literal(chars[i..end].iter().collect()));
        } else {
            let mut runs = Vec::new();
            let mut j = i;
            while j < end {
                let run_end = chars[j..end].iter().position(|&c| c != chars[j]).map_or(end, |n| j + n);
                runs.push(chars[j..run_end].iter().collect::<String>());
                j = run_end;
            }
            if !runs.iter().all(|run| DATE_FORMAT_TOKENS.contains(&run.as_str())) {
                return None;
            }
            pieces.extend(runs.into_iter().map(Piece::Token));
        }
        i = end;
    }
    Some(pieces)
}

/// `String(value).padStart(width, '0')`: on the text, so `-5` pads to `00-5`.
fn pad(value: i64, width: usize) -> String {
    let text = value.to_string();
    format!("{}{text}", "0".repeat(width.saturating_sub(text.len())))
}

fn date_format(value: &Js, pattern: &Js) -> Js {
    let Some((_, ms)) = coerce_to_datetime(value) else { return Js::Null };
    if pattern.is_nullish() {
        return Js::Null;
    }
    let Some(pieces) = read_date_format(&pattern.to_js_string()) else { return Js::Null };
    let f = js_date::utc_fields(ms);
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Literal(text) => out.push_str(&text),
            Piece::Token(token) => out.push_str(&match token.as_str() {
                "YYYY" => pad(f.year, 4),
                // `%` keeps the dividend's sign, as JavaScript's does.
                "YY" => pad(f.year % 100, 2),
                "MMMM" => MONTH_FULL[f.month as usize].to_string(),
                "MMM" => MONTH_FULL[f.month as usize][..3].to_string(),
                "MM" => pad(f.month + 1, 2),
                "M" => (f.month + 1).to_string(),
                "DD" => pad(f.day, 2),
                "D" => f.day.to_string(),
                "dddd" => WEEKDAY_FULL[f.weekday as usize].to_string(),
                "ddd" => WEEKDAY_FULL[f.weekday as usize][..3].to_string(),
                "HH" => pad(f.hours, 2),
                "H" => f.hours.to_string(),
                "mm" => pad(f.minutes, 2),
                "m" => f.minutes.to_string(),
                "ss" => pad(f.seconds, 2),
                "s" => f.seconds.to_string(),
                other => unreachable!("{other} passed the token check"),
            }),
        }
    }
    Js::str(out)
}

// ── TEXT ─────────────────────────────────────────────────────────────────────

fn text_regex_extract(args: &[Js]) -> Result<Js, EvalError> {
    let (text, pattern, group) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if text.is_nullish() || pattern.is_nullish() {
        return Ok(Js::Null);
    }
    let regex = match Regex::new(&pattern.to_js_string()) {
        Ok(regex) => regex,
        Err(RegexError::Syntax) => return Ok(Js::Null),
    };
    let Some(groups) = regex.exec(&text.to_js_string()) else { return Ok(Js::Null) };
    let index = if args.len() > 2 { group.to_number() } else if groups.len() > 1 { 1.0 } else { 0.0 };
    if !js::is_integer(index) || index < 0.0 || index >= groups.len() as f64 {
        return Ok(Js::Null);
    }
    match &groups[index as usize] {
        None => Ok(Js::Null),
        Some(found) => Ok(Js::str(found.as_str())),
    }
}

/// `TEXT.SLUG`: `normalize('NFKD')`, the combining diacriticals
/// (U+0300–U+036F) dropped, lower-cased, each run of anything but `a-z0-9`
/// one dash, and none at either end.
fn text_slug(value: &Js, services: &dyn EnvServices) -> Result<Js, EvalError> {
    if value.is_nullish() {
        return Ok(Js::Null);
    }
    let text = value.to_js_string();
    let decomposed = if text.is_ascii() { text } else { services.normalize(&text, NormalForm::Nfkd) };
    let bare: String = decomposed.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let mut slug = String::new();
    let mut gap = false;
    for c in js::to_lower_case(&bare).chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            gap = false;
            slug.push(c);
        } else {
            gap = true;
        }
    }
    Ok(Js::str(slug))
}

fn text_pairs(record: &Js, separator: &Js) -> Js {
    let record = match record {
        Js::Object(record) => record.clone(),
        Js::File(file) => std::rc::Rc::new(JsObject::clone_of(&file.display)),
        _ => return Js::Null,
    };
    let separator = match separator {
        Js::String(s) => s.as_str(),
        _ => " | ",
    };
    let parts: Vec<String> = record
        .entries()
        .iter()
        // A nested node or edge (an object or list) is skipped, not printed.
        .filter(|(_, v)| !matches!(v, Js::Array(_) | Js::Object(_) | Js::Record(_) | Js::File(_)))
        .map(|(k, v)| format!("{k}={}", if v.is_nullish() { String::new() } else { v.to_js_string() }))
        .collect();
    Js::str(parts.join(separator))
}

/// `toStableJson`: keys sorted as texts (by code point), `-0` as `0`, non-finite numbers
/// and absence as null, a file the engine holds as its descriptor (a dict
/// with a file's keys is a dict).
fn to_stable_json(value: &Js) -> Js {
    match value {
        Js::Undefined | Js::Null => Js::Null,
        // Read down to its fields first (`plainValueOf`).
        Js::Record(_) => Js::object(JsObject::new()),
        Js::Bool(_) | Js::String(_) => value.clone(),
        Js::Number(n) => if n.is_finite() { Js::Number(*n + 0.0) } else { Js::Null },
        Js::Array(list) => crate::deep::walking(|| Js::array(list.items().iter().map(to_stable_json).collect())),
        Js::File(file) => {
            let mut out = JsObject::new();
            for key in ["contentType", "kind", "name", "size"] {
                let field = if key == "kind" { Js::str("file") } else { file.display.get(key).map_or(Js::Null, to_stable_json) };
                out.set(key.into(), field);
            }
            Js::object(out)
        }
        Js::Object(object) => crate::deep::walking(|| {
            let mut out = JsObject::new();
            let mut entries: Vec<&(String, Js)> = object.entries().iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (key, item) in entries {
                out.set(key.clone(), to_stable_json(item));
            }
            Js::object(out)
        }),
    }
}

fn text_serialise(value: &Js, format: &Js) -> Result<Js, EvalError> {
    match format {
        // `toStableJson` recurses through a value that holds itself until
        // V8's stack runs out.
        Js::String(f) if f == "JSON" && js::holds_itself(value) => {
            Err(EvalError::Thrown { class: crate::eval::ErrorClass::RangeError, message: js::stack_overflow().message })
        }
        Js::String(f) if f == "JSON" => Ok(Js::str(js::json_stringify(&to_stable_json(value), 2))),
        // `JSON.stringify(format)`, which is `undefined` for `undefined`.
        Js::Undefined => Err(EvalError::error("TEXT.SERIALISE: unknown format undefined".to_string())),
        other => Err(EvalError::error(format!("TEXT.SERIALISE: unknown format {}", js::json_stringify(other, 0)))),
    }
}

// ── URL ──────────────────────────────────────────────────────────────────────

/// `URL.HOST`: the `hostname` WHATWG URL parsing finds (`new URL`, as
/// crate::url_parts reads it), after the TypeScript's own reading of what to
/// parse.
fn url_host(value: &Js) -> Result<Js, EvalError> {
    if value.is_nullish() {
        return Ok(Js::Null);
    }
    let text = value.to_js_string();
    let raw = js::trim(&text);
    if raw.is_empty() {
        return Ok(Js::Null);
    }
    // A scheme-less address parses under an assumed `http://`; a relative
    // path or an opaque uri has no host either way.
    let attempt = if raw.contains("://") {
        raw.to_string()
    } else if raw.starts_with('/') || is_opaque_uri(raw) {
        return Ok(Js::Null);
    } else {
        format!("http://{raw}")
    };
    // No host (`file:///x`), or userinfo: `joe@acme.com` is an email.
    Ok(match crate::url_parts::parse(&attempt) {
        Some(url) if !url.hostname.is_empty() && url.username.is_empty() => Js::str(url.hostname),
        _ => Js::Null,
    })
}

/// `/^[a-zA-Z][a-zA-Z0-9+-]*:(?!\/\/)/`
fn is_opaque_uri(raw: &str) -> bool {
    let b = raw.as_bytes();
    if !b.first().is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    let end = 1 + b[1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'+' || **c == b'-').count();
    b.get(end) == Some(&b':') && !raw[end + 1..].starts_with("//")
}

// ── DATE.TODAY and DATETIME.AT (lf-platform's packages/legacy-lang/timezone) ───────────────────

/// cron's `cronTimezoneError`: `Intl` refuses the zone.
fn zone_problem(zone: &str, services: &dyn EnvServices) -> Option<String> {
    (zone.is_empty() || services.tz_convert("1970-01-01T00:00:00.000Z", zone).is_none()).then(|| {
        format!("'{zone}' is not a recognised IANA time zone (e.g. \"Europe/London\", \"America/New_York\", \"UTC\")")
    })
}

/// `Date.UTC(year, month - 1, day, hour, minute, second)`, two-digit years
/// read as 19xx as it reads them.
fn date_utc(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> f64 {
    let year = if (0..=99).contains(&year) { 1900 + year } else { year };
    (js_date::days_from_civil(year, month, day) * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1000) as f64
}

/// `wallAsUTC(localFields(instant, zone))`: the instant's wall reading in
/// `zone`, as a UTC epoch.
fn wall_as_utc(instant: f64, zone: &str, services: &dyn EnvServices) -> f64 {
    let f = services
        .tz_convert(&js_date::to_iso_string(instant), zone)
        .unwrap_or_else(|| panic!("{zone} was a zone a moment ago"));
    date_utc(f.year, f.month, f.day, f.hour, f.minute, f.second)
}

/// `DATE.TODAY(zone)`: the calendar date the run's pinned instant falls on
/// in `zone` (`zonedDateString`).
fn date_today(zone: &Js, around: Surroundings<'_>) -> Result<Js, EvalError> {
    if zone.is_nullish() {
        return Ok(Js::Null);
    }
    let zone = zone.to_js_string();
    if let Some(problem) = zone_problem(&zone, around.services) {
        return Err(EvalError::error(format!("DATE.TODAY(zone) — {problem}")));
    }
    let now = around.now.ok_or_else(|| EvalError::error("DATE.TODAY(zone) was evaluated with no pinned instant".into()))?;
    let f = around.services.tz_convert(&js_date::to_iso_string(now), &zone).expect("a zone just accepted");
    Ok(Js::str(format!("{}-{:02}-{:02}", f.year, f.month, f.day)))
}

/// `DATETIME.AT(date, time, zone)`: `instantAtZonedWallTime`, answered
/// through the zone's wall readings alone, as the TypeScript does.
fn datetime_at(args: &[Js], services: &dyn EnvServices) -> Result<Js, EvalError> {
    let (date, time, zone) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if date.is_nullish() || time.is_nullish() || zone.is_nullish() {
        return Ok(Js::Null);
    }
    let Some(parts) = read_date_parts(&date) else {
        return Err(EvalError::error(format!(
            "DATETIME.AT(date, time, zone) — '{}' is not a calendar date. Its first argument is a day: DATE.TODAY(zone), a date field, DATE.ADD_DAYS(…) or DATE.PARSE(text).",
            date.to_js_string()
        )));
    };
    let time = time.to_js_string();
    let Some((hour, minute)) = read_wall_clock_time(&time) else {
        return Err(EvalError::error(format!(
            "DATETIME.AT(date, time, zone) — '{time}' is not a time of day — write it as 24-hour HH:mm (e.g. \"07:00\", \"18:30\")"
        )));
    };
    let zone = zone.to_js_string();
    if let Some(problem) = zone_problem(&zone, services) {
        return Err(EvalError::error(format!("DATETIME.AT(date, time, zone) — {problem}")));
    }
    let wanted = date_utc(parts.y, parts.m, parts.d, hour, minute, 0);
    let offset = |instant: f64| wall_as_utc(instant, &zone, services) - instant;
    let seed = wanted - offset(wanted);
    // A day either side straddles any one transition, so both offsets are
    // seen; an ambiguous reading takes the earlier instant.
    let guesses: Vec<f64> = [-86_400_000.0, 0.0, 86_400_000.0].iter().map(|d| wanted - offset(seed + d)).collect();
    let real = guesses.iter().copied().filter(|g| wall_as_utc(*g, &zone, services) == wanted).reduce(f64::min);
    let instant = match real {
        Some(instant) => instant,
        // A reading the clock skips: the first instant at or after it.
        None => {
            const SPAN: f64 = 26.0 * 3_600_000.0;
            let mut before = guesses.iter().copied().reduce(f64::min).unwrap() - SPAN;
            let mut after = guesses.iter().copied().reduce(f64::max).unwrap() + SPAN;
            while after - before > 1.0 {
                let mid = before + ((after - before) / 2.0).floor();
                if wall_as_utc(mid, &zone, services) >= wanted { after = mid } else { before = mid }
            }
            after
        }
    };
    js_date::time_clip(instant)
        .map(|ms| Js::str(js_date::to_iso_string(ms)))
        .ok_or_else(|| EvalError::Thrown { class: crate::eval::ErrorClass::RangeError, message: "Invalid time value".into() })
}

/// `readWallClockTime`: `/^([01]\d|2[0-3]):([0-5]\d)$/` on the trimmed text.
fn read_wall_clock_time(time: &str) -> Option<(i64, i64)> {
    let t = js::trim(time).as_bytes();
    let digit = |b: u8| b.is_ascii_digit().then(|| i64::from(b - b'0'));
    let [h1, h2, b':', m1, m2] = t else { return None };
    let (hour, minute) = (digit(*h1)? * 10 + digit(*h2)?, digit(*m1)? * 10 + digit(*m2)?);
    (hour <= 23 && minute <= 59).then_some((hour, minute))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around() -> Surroundings<'static> {
        Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Default::default() }
    }

    fn call(id: &str, args: Vec<Js>) -> Js {
        let result = if FLAT.contains(&id) { apply_flat(id, &args) } else { apply_namespaced(id, &args, around()) };
        result.unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }

    /// The namespaced built-ins are the vocabulary's family functions
    /// (`is_namespaced` reads them), and `apply_namespaced` has an arm for
    /// each and for nothing else, so a function added to the vocabulary
    /// cannot check clean and then fail the run as an unknown built-in, and
    /// an arm cannot outlive the function it evaluated. No exceptions: every
    /// id the lowering writes for a family call is evaluated here.
    #[test]
    fn every_family_function_of_the_vocabulary_has_an_arm_and_every_arm_a_function() {
        let ids: Vec<&str> = movement_parser::lowering::vocabulary::vocabulary().families.iter().flat_map(|f| f.functions.iter().map(|g| g.id)).collect();
        for id in &ids {
            assert!(is_namespaced(id) && is_builtin(id), "{id}");
            if let Err(EvalError::Thrown { message, .. }) = apply_namespaced(id, &[], around()) {
                assert!(!message.starts_with("unknown built-in function"), "{id} has no arm in apply_namespaced");
            }
        }
        let source = include_str!("stdlib.rs");
        let start = source.find("pub fn apply_namespaced(").unwrap();
        let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
        let arms: Vec<&str> = body
            .lines()
            .filter(|line| line.trim_start().starts_with('"') && line.contains("=>"))
            .flat_map(|line| line.split("=>").next().unwrap().split('|').map(|id| id.trim().trim_matches('"')))
            .collect();
        assert_eq!(arms.len(), ids.len(), "arms {arms:?}");
        for arm in arms {
            assert!(ids.contains(&arm), "the arm {arm} evaluates no function of the vocabulary");
        }
    }

    /// `Text.serialise` of a value as deep as a loop makes one writes text
    /// quadratic in the depth, so the stable form it writes from is what is
    /// asked for here.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_deep_value_has_a_stable_form_without_ending_the_process() {
        use crate::deep::testing::{nested_lists, nested_maps, on_a_small_stack, LEVELS};
        let (lists, maps) = on_a_small_stack(|| {
            let depth = |mut value: Js| {
                let mut levels = 0;
                loop {
                    let next = match &value {
                        Js::Array(list) => list.items().first().cloned(),
                        Js::Object(object) => object.get("v").cloned(),
                        _ => None,
                    };
                    match next {
                        Some(inside) => {
                            value = inside;
                            levels += 1;
                        }
                        None => return (levels, value.to_js_string()),
                    }
                }
            };
            (depth(to_stable_json(&nested_lists(s("leaf")))), depth(to_stable_json(&nested_maps(s("leaf")))))
        });
        assert_eq!(lists, (LEVELS, "leaf".to_string()));
        assert_eq!(maps, (LEVELS, "leaf".to_string()));
    }

    /// `Js` has no `PartialEq` (`===` compares a list by identity), so two
    /// plain answers are compared by how they print.
    fn same(left: Js, right: Js) {
        assert_eq!(format!("{left:?}"), format!("{right:?}"));
    }

    #[test]
    fn number_folds_answer_todays_numbers() {
        let n = |xs: &[f64]| Js::array(xs.iter().map(|x| Js::Number(*x)).collect());
        same(call("number.sum", vec![n(&[3.0, 1.0, 2.0])]), Js::Number(6.0));
        same(call("number.sum", vec![n(&[])]), Js::Number(0.0));
        same(call("number.average", vec![n(&[1.0, 2.0])]), Js::Number(1.5));
        same(call("number.average", vec![n(&[])]), Js::Null);
        same(call("number.smallest", vec![n(&[3.0, 1.0, 2.0])]), Js::Number(1.0));
        same(call("number.largest", vec![n(&[3.0, 1.0, 2.0])]), Js::Number(3.0));
        same(call("number.smallest", vec![n(&[])]), Js::Null);
        same(call("number.sum", vec![Js::array(vec![Js::Number(1.0), s("a")])]), Js::Null);
    }

    /// An absent member is skipped: the average divides by the members
    /// present, and a list with none present answers as an empty one.
    #[test]
    fn number_folds_skip_an_absent_member() {
        let list = |items: Vec<Js>| Js::array(items);
        let gappy = || list(vec![Js::Number(4.0), Js::Null, Js::Undefined, Js::Number(2.0)]);
        same(call("number.sum", vec![gappy()]), Js::Number(6.0));
        same(call("number.average", vec![gappy()]), Js::Number(3.0));
        same(call("number.smallest", vec![gappy()]), Js::Number(2.0));
        same(call("number.largest", vec![gappy()]), Js::Number(4.0));
        // Below 0, a skipped member is not read as 0.
        same(call("number.largest", vec![list(vec![Js::Number(-3.0), Js::Null])]), Js::Number(-3.0));
        same(call("number.smallest", vec![list(vec![Js::Number(3.0), Js::Null])]), Js::Number(3.0));
        let none = || list(vec![Js::Null, Js::Undefined]);
        same(call("number.sum", vec![none()]), Js::Number(0.0));
        for fold in ["number.average", "number.smallest", "number.largest"] {
            same(call(fold, vec![none()]), Js::Null);
        }
    }

    /// A member of another type is read as `+` reads its operand.
    #[test]
    fn number_folds_read_a_member_of_another_type_as_plus_does() {
        let list = |items: Vec<Js>| Js::array(items);
        let plus = |member: &Js| crate::filter::arithmetic(movement_parser::lowering::expression::ArithmeticOp::Add, 1.0, member.to_number());
        for member in [s("5"), Js::Bool(true), Js::Bool(false), s(" 2 "), s("a"), Js::object(crate::js::JsObject::new())] {
            let summed = call("number.sum", vec![list(vec![Js::Number(1.0), member.clone()])]);
            match plus(&member) {
                Js::Number(n) if n.is_nan() => same(summed, Js::Null),
                answer => same(summed, answer),
            }
        }
        same(call("number.largest", vec![list(vec![s("5"), Js::Number(2.0)])]), Js::Number(5.0));
        same(call("number.average", vec![list(vec![Js::Bool(true), Js::Number(2.0)])]), Js::Number(1.5));
    }

    #[test]
    fn number_folds_over_no_number_infinity_and_no_list() {
        let list = |items: Vec<Js>| Js::array(items);
        same(call("number.sum", vec![list(vec![Js::Number(1.0), Js::Number(f64::NAN)])]), Js::Null);
        same(call("number.smallest", vec![list(vec![Js::Number(1.0), Js::Number(f64::NAN)])]), Js::Null);
        same(call("number.largest", vec![list(vec![Js::Number(1.0), Js::Number(f64::INFINITY)])]), Js::Number(f64::INFINITY));
        same(call("number.smallest", vec![list(vec![Js::Number(1.0), Js::Number(f64::NEG_INFINITY)])]), Js::Number(f64::NEG_INFINITY));
        same(call("number.sum", vec![list(vec![Js::Number(f64::INFINITY), Js::Number(f64::NEG_INFINITY)])]), Js::Null);
        // Anything not a list is one member, and nothing is none.
        same(call("number.sum", vec![Js::Number(5.0)]), Js::Number(5.0));
        same(call("number.average", vec![Js::Number(5.0)]), Js::Number(5.0));
        same(call("number.sum", vec![Js::Null]), Js::Number(0.0));
        same(call("number.largest", vec![Js::Undefined]), Js::Null);
    }

    /// What `List.sum`, `List.avg`, `List.min` and `List.max` answered in 0.16
    /// (`git show 0002db8ae5:crates/movement-engine/src/eval.rs`, `aggregate`,
    /// near line 753), written out here: the old fold no longer runs, and the
    /// frozen record holds none of its answers, so this is a reading of that
    /// code, not a recording. Every member was read as `+` reads it
    /// (`to_number`), a number that is not one as 0 in a sum and an average.
    fn old_fold(fold: &str, members: &[Js]) -> Js {
        let or_zero = |n: f64| if n.is_nan() || n == 0.0 { 0.0 } else { n };
        let sum = || members.iter().fold(0.0, |acc, v| acc + or_zero(v.to_number()));
        match fold {
            "sum" => Js::Number(sum()),
            "avg" if members.is_empty() => Js::Null,
            "avg" => Js::Number(sum() / members.len() as f64),
            "min" if members.is_empty() => Js::Null,
            "min" => Js::Number(math_min(members.iter().map(Js::to_number))),
            "max" if members.is_empty() => Js::Null,
            "max" => Js::Number(math_max(members.iter().map(Js::to_number))),
            other => panic!("not a fold: {other}"),
        }
    }

    const FOLDS: [(&str, &str); 4] = [("sum", "number.sum"), ("avg", "number.average"), ("min", "number.smallest"), ("max", "number.largest")];

    /// The rewrites of the four folds answer what the old ones did over a
    /// list of numbers none of which is absent or not a number: an ordinary
    /// list, an empty one, a single member, negative, fractional and zero
    /// members, a member that is the empty text (read as 0 by both), and
    /// infinities. So the renames hold for those lists.
    #[test]
    fn the_number_folds_answer_what_the_old_folds_did_over_numbers() {
        let n = |xs: &[f64]| xs.iter().map(|x| Js::Number(*x)).collect::<Vec<_>>();
        let lists = [
            n(&[3.0, 1.0, 2.0]),
            n(&[]),
            n(&[7.5]),
            n(&[-3.0, -0.5, -10.0]),
            n(&[0.1, 0.2, 0.3]),
            n(&[0.0, -0.0]),
            n(&[-0.0]),
            n(&[1e308, 1e308]),
            n(&[f64::INFINITY, 1.0]),
            n(&[f64::NEG_INFINITY, 1.0]),
            vec![Js::Number(4.0), s(""), Js::Number(2.0)],
        ];
        for list in lists {
            for (old, new) in FOLDS {
                same(call(new, vec![Js::array(list.clone())]), old_fold(old, &list));
            }
        }
    }

    /// The differences, each pinned: an absent member is 0 to the old
    /// average, smallest and largest (the sum adds 0 alike), and a member
    /// that is no number (one past the largest number makes it; a module may
    /// hand back text for a number) was 0 in a sum and an average, and made
    /// the smallest and largest one, where each rewrite answers absent. The
    /// sum of an infinity and its opposite was such a number too. So the four
    /// renames are made only with `--all`.
    #[test]
    fn the_number_folds_differ_from_the_old_folds_for_an_absent_member_and_a_number_that_is_not_one() {
        let absent = vec![Js::Number(4.0), Js::Null, Js::Number(2.0)];
        same(call("number.sum", vec![Js::array(absent.clone())]), old_fold("sum", &absent));
        same(old_fold("avg", &absent), Js::Number(2.0));
        same(call("number.average", vec![Js::array(absent.clone())]), Js::Number(3.0));
        same(old_fold("min", &absent), Js::Number(0.0));
        same(call("number.smallest", vec![Js::array(absent.clone())]), Js::Number(2.0));
        same(old_fold("max", &vec![Js::Number(-3.0), Js::Null]), Js::Number(0.0));
        same(call("number.largest", vec![Js::array(vec![Js::Number(-3.0), Js::Null])]), Js::Number(-3.0));
        for no_number in [Js::Number(f64::NAN), s("abc")] {
            let list = vec![Js::Number(4.0), no_number, Js::Number(2.0)];
            same(old_fold("sum", &list), Js::Number(6.0));
            same(old_fold("avg", &list), Js::Number(2.0));
            same(old_fold("min", &list), Js::Number(f64::NAN));
            same(old_fold("max", &list), Js::Number(f64::NAN));
            for (_, new) in FOLDS {
                same(call(new, vec![Js::array(list.clone())]), Js::Null);
            }
        }
        let opposite = vec![Js::Number(f64::INFINITY), Js::Number(f64::NEG_INFINITY)];
        same(old_fold("sum", &opposite), Js::Number(f64::NAN));
        same(call("number.sum", vec![Js::array(opposite)]), Js::Null);
    }

    /// Gleam's `float.to_precision`: multiply, round half away from zero,
    /// divide; a negative `places` rounds to tens, hundreds and so on.
    #[test]
    fn to_precision_is_gleams() {
        let at = |x: f64, p: f64| call("number.to_precision", vec![Js::Number(x), Js::Number(p)]);
        same(at(2.345, 2.0), Js::Number(2.35));
        // The binary value of 1.005 is below 1.005, so Gleam answers 1 too.
        same(at(1.005, 2.0), Js::Number(1.0));
        same(at(0.125, 2.0), Js::Number(0.13));
        same(at(-2.345, 2.0), Js::Number(-2.35));
        same(at(1234.5, 0.0), Js::Number(1235.0));
        same(at(1234.0, -2.0), Js::Number(1200.0));
        // Places are truncated toward zero.
        same(at(2.5, 1.9), Js::Number(2.5));
        for places in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            same(at(2.5, places), Js::Null);
        }
        same(call("number.to_precision", vec![Js::Number(2.5)]), Js::Null);
    }

    /// Places that are absent answer absent, as places that are no finite
    /// number do (a null was read as 0 places).
    #[test]
    fn to_precision_of_absent_places_is_absent() {
        for places in [Js::Null, Js::Undefined] {
            same(call("number.to_precision", vec![Js::Number(2.5), places]), Js::Null);
        }
    }

    /// Where ten to the places, or the number times it, is past what a
    /// number holds there is nothing to round at that scale: finer places
    /// leave the number as it is, coarser ones answer 0.
    #[test]
    fn to_precision_past_what_a_number_holds() {
        let at = |x: f64, p: f64| call("number.to_precision", vec![Js::Number(x), Js::Number(p)]);
        same(at(1e10, 300.0), Js::Number(1e10));
        same(at(2.0, 400.0), Js::Number(2.0));
        same(at(5.0, -400.0), Js::Number(0.0));
        same(at(-5.0, -400.0), Js::Number(0.0));
        same(at(1.7e308, -308.0), Js::Number(1.7e308));
        same(at(-1.7e308, -308.0), Js::Number(-1.7e308));
        same(at(1.2e308, -308.0), Js::Number(1e308));
    }

    /// A present `x` is read as `Number.round` reads it (and so as `+`
    /// does), and a reading that is no number is absent. An absent `x` is
    /// absent, where `Number.round` of null answers 0.
    #[test]
    fn to_precision_reads_a_present_number_as_round_does() {
        let record = Js::object(crate::js::JsObject::new());
        for x in [s("5"), Js::Bool(true), Js::Bool(false), s(" 2.5 "), s("a"), record, s("")] {
            let rounded = call("round", vec![x.clone()]);
            let expected = match rounded {
                Js::Number(n) if n.is_nan() => Js::Null,
                other => other,
            };
            same(call("number.to_precision", vec![x.clone(), Js::Number(0.0)]), expected);
        }
        same(call("round", vec![Js::Null]), Js::Number(0.0));
        same(call("number.to_precision", vec![Js::Null, Js::Number(0.0)]), Js::Null);
        same(call("number.to_precision", vec![Js::Undefined, Js::Number(0.0)]), Js::Null);
    }

    #[test]
    fn date_extremes_compare_dates() {
        let d = |xs: &[&str]| Js::array(xs.iter().map(|x| s(x)).collect());
        same(call("date.earliest", vec![d(&["2026-10-31", "2026-01-05", "2026-12-01"])]), s("2026-01-05"));
        same(call("date.latest", vec![d(&["2026-10-31", "2026-01-05", "2026-12-01"])]), s("2026-12-01"));
        same(call("date.earliest", vec![d(&[])]), Js::Null);
        same(call("date.latest", vec![d(&[])]), Js::Null);
        same(call("date.earliest", vec![Js::array(vec![Js::Null, s("not a date"), s("2026-02-01")])]), s("2026-02-01"));
        same(call("datetime.earliest", vec![d(&["2026-01-01T10:00:00Z", "2026-01-01T09:30:00+00:00"])]), s("2026-01-01T09:30:00+00:00"));
        same(call("datetime.latest", vec![d(&["2026-01-01T10:00:00Z", "2026-01-01T09:30:00+00:00"])]), s("2026-01-01T10:00:00Z"));
    }

    /// An absent member, or one that reads as no date, is skipped; a list
    /// with none left is the empty list's answer. The member is answered as
    /// it was held, and of two at the same instant the first.
    #[test]
    fn date_extremes_skip_what_is_no_date_and_keep_the_member_as_held() {
        let list = |items: Vec<Js>| Js::array(items);
        for fold in ["date.earliest", "date.latest", "datetime.earliest", "datetime.latest"] {
            same(call(fold, vec![list(vec![Js::Null, Js::Undefined, s("not a date")])]), Js::Null);
            same(call(fold, vec![Js::Null]), Js::Null);
            same(call(fold, vec![Js::Undefined]), Js::Null);
        }
        let ties = || list(vec![s("2026-03-01T00:00:00Z"), s("2026-03-01T01:00:00+01:00"), Js::Undefined]);
        same(call("datetime.earliest", vec![ties()]), s("2026-03-01T00:00:00Z"));
        same(call("datetime.latest", vec![ties()]), s("2026-03-01T00:00:00Z"));
        // Anything not a list is one member.
        same(call("date.latest", vec![s("2026-05-05")]), s("2026-05-05"));
        // A boolean is no date: the epoch reading would take it for 0 or 1.
        for fold in ["date.earliest", "date.latest", "datetime.earliest", "datetime.latest"] {
            same(call(fold, vec![list(vec![Js::Bool(true), Js::Bool(false)])]), Js::Null);
            same(call(fold, vec![list(vec![Js::Bool(false), s("2026-03-13"), Js::Bool(true)])]), s("2026-03-13"));
        }
    }

    /// Members are compared as instants, a date as midnight UTC: 23:30 at
    /// -05:00 on the 12th is 04:30 UTC on the 13th, after the 13th's midnight.
    #[test]
    fn date_extremes_compare_instants_and_answer_the_member_as_held() {
        let across = || Js::array(vec![s("2026-03-12T23:30:00-05:00"), s("2026-03-13")]);
        same(call("date.earliest", vec![across()]), s("2026-03-13"));
        same(call("date.latest", vec![across()]), s("2026-03-12T23:30:00-05:00"));
    }

    #[test]
    fn date_extremes_of_one_member_answer_it_and_read_a_number_as_epoch_milliseconds() {
        for fold in ["date.earliest", "date.latest", "datetime.earliest", "datetime.latest"] {
            same(call(fold, vec![Js::array(vec![s("2026-03-13")])]), s("2026-03-13"));
        }
        // A number is the instant that many milliseconds after the epoch, so
        // 1 is before any date written out.
        let mixed = || Js::array(vec![s("2026-03-13"), Js::Number(1.0)]);
        same(call("date.earliest", vec![mixed()]), Js::Number(1.0));
        same(call("datetime.latest", vec![mixed()]), s("2026-03-13"));
    }

    fn texts(js: Js) -> Vec<String> {
        match js {
            Js::Array(items) => items.items().iter().map(|v| v.to_js_string()).collect(),
            other => panic!("not a list: {other:?}"),
        }
    }

    #[test]
    fn typed_sorts_compare_their_type() {
        let list = |items: Vec<Js>| Js::array(items);
        let n = Js::Number;
        assert_eq!(texts(call("number.sort", vec![list(vec![n(10.0), n(9.0), Js::Null])])), ["9", "10", "null"]);
        assert_eq!(texts(call("text.sort", vec![list(vec![s("10"), s("9")])])), ["10", "9"]);
        assert_eq!(texts(call("date.sort", vec![list(vec![s("2026-10-31"), s("2026-01-05")]), s("desc")])), ["2026-10-31", "2026-01-05"]);
        assert_eq!(texts(call("datetime.sort", vec![list(vec![s("2026-01-01T10:00:00Z"), s("2026-01-01T10:00:00.5Z")])])), ["2026-01-01T10:00:00Z", "2026-01-01T10:00:00.5Z"]);
        // Descending reverses the members that rank; the rest stay last, in
        // the order they came. A number member of a text sort is its text.
        assert_eq!(texts(call("number.sort", vec![list(vec![Js::Undefined, n(1.0), s("x"), n(3.0), s("2")]), s("desc")])), ["3", "2", "1", "undefined", "x"]);
        assert_eq!(texts(call("text.sort", vec![list(vec![s("b"), Js::Null, n(10.0), s("a")]), s("desc")])), ["b", "a", "10", "null"]);
        // Nothing is no members, and anything not a list is one.
        assert_eq!(texts(call("text.sort", vec![Js::Null])), Vec::<String>::new());
        assert_eq!(texts(call("number.sort", vec![n(4.0)])), ["4"]);
    }

    /// `Date.earliest` is the first present member of `Date.sort`, and
    /// `Date.latest` the first of the descending sort: one reading of a
    /// member's instant (`order_limit::member_instant`), whatever the list
    /// holds.
    #[test]
    fn earliest_is_the_first_of_the_sorted_list() {
        let lists = || {
            vec![
                Js::array(vec![s("2026-03-01"), s("bad"), Js::Null, s("2026-01-02"), s("2026-01-02")]),
                Js::array(vec![s("2026-03-01"), Js::Bool(true), Js::Number(5.0), s("2026-01-02T00:00:00Z"), s("2026-01-02")]),
                Js::array(vec![Js::Bool(false), s("bad"), Js::Undefined]),
                Js::array(vec![s("2026-03-12T23:30:00-05:00"), s("2026-03-13"), s("2026-03-13T04:30:00Z")]),
            ]
        };
        for (earliest, latest, sort) in [("date.earliest", "date.latest", "date.sort"), ("datetime.earliest", "datetime.latest", "datetime.sort")] {
            for list in lists() {
                let first = |sorted: Js| match sorted {
                    Js::Array(items) => items.items().first().filter(|m| crate::order_limit::member_instant(m).is_some()).cloned().unwrap_or(Js::Null),
                    other => panic!("not a list: {other:?}"),
                };
                same(call(earliest, vec![list.clone()]), first(call(sort, vec![list.clone()])));
                same(call(latest, vec![list.clone()]), first(call(sort, vec![list.clone(), s("desc")])));
            }
        }
        // The plan's list: the first of the two equal dates, and nothing
        // unreadable before a date.
        let plan = Js::array(vec![s("2026-03-01"), s("bad"), Js::Null, s("2026-01-02"), s("2026-01-02")]);
        assert_eq!(texts(call("date.sort", vec![plan.clone()])), ["2026-01-02", "2026-01-02", "2026-03-01", "bad", "null"]);
        assert_eq!(texts(call("date.sort", vec![plan, s("desc")])), ["2026-03-01", "2026-01-02", "2026-01-02", "bad", "null"]);
    }

    /// The orders `sort` gave and the typed sort of the list's type gives,
    /// ascending then descending: the old plain arm and the old keyed op
    /// both ranked by `order_limit::sort_by_order_key` (what walk `ORDER BY`
    /// still ranks by), the plain over the members, the keyed over what its
    /// function answered; the typed sort's plain function and its keyed op
    /// rank by `sort_by_order_key_as`, so each is asked here of the same
    /// list, the keyed one by the members as their own keys.
    fn both_ways(kind: SortCompare, members: Vec<Js>) -> [(Vec<String>, Vec<String>); 2] {
        let id = movement_parser::surface::table::typed_sort(kind).plain.to_ascii_lowercase();
        let named = |order: Vec<usize>| order.into_iter().map(|i| members[i].to_js_string()).collect::<Vec<_>>();
        [(OrderDirection::Asc, "asc"), (OrderDirection::Desc, "desc")].map(|(direction, order)| {
            let old = named(crate::order_limit::sort_by_order_key(&members, Some(direction)));
            let plain = texts(call(&id, vec![Js::array(members.clone()), s(order)]));
            let keyed = named(crate::order_limit::sort_by_order_key_as(kind, &members, Some(direction)));
            assert_eq!(plain, keyed, "{id} {order}: the plain and keyed typed sorts agree");
            (old, plain)
        })
    }

    /// Where `sort` and the typed sort of the list's type agree, and where
    /// not: the record Task 5.5's safe flags rest on (numbers, text and ten
    /// character dates agree for every well formed value; date and times do
    /// not).
    #[test]
    fn the_old_sort_and_the_typed_sort_agree_on_well_formed_values() {
        let n = Js::Number;
        let agree = |kind, members: Vec<Js>| {
            for (old, new) in both_ways(kind, members) {
                assert_eq!(old, new);
            }
        };
        // Numbers: negative, zero, absent (null and undefined) last.
        agree(SortCompare::Number, vec![n(3.0), n(-2.0), Js::Null, n(0.0), n(-0.5), Js::Undefined, n(10.0), n(0.0)]);
        // Text: by code point (capitals first), digits as text, empty first.
        agree(SortCompare::Text, vec![s("bob"), s("Zoe"), s(""), s("10"), s("9"), Js::Null, s("adam"), s("Adam")]);
        // Ten character dates, in and out of order, an absent one.
        agree(SortCompare::Date, vec![s("2026-03-01"), s("2025-12-31"), Js::Null, s("2026-01-02"), s("2026-01-02"), s("2024-02-29")]);
        agree(SortCompare::Date, vec![s("2024-01-01"), s("2025-01-01"), s("2026-01-01")]);
        // Date and times written alike (one precision, `Z`) agree.
        agree(SortCompare::Datetime, vec![s("2026-01-01T10:00:00Z"), s("2025-06-01T09:00:00Z"), Js::Null, s("2026-01-01T09:59:59Z")]);
    }

    /// Every difference found, each for a value that is not well formed for
    /// the list's type (a NaN, a date that is no date, a member of another
    /// type), or for date and times written with another precision or offset,
    /// which is why `DateTime.sort` is applied only when asked.
    #[test]
    fn the_old_sort_and_the_typed_sort_differ_on_these() {
        let n = Js::Number;
        let orders = |kind, members: Vec<Js>| both_ways(kind, members).map(|(old, new)| [old, new]);
        let strs = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let pinned = |kind, members: Vec<Js>, asc: [&[&str]; 2], desc: [&[&str]; 2]| {
            assert_eq!(orders(kind, members), [[strs(asc[0]), strs(asc[1])], [strs(desc[0]), strs(desc[1])]]);
        };
        // A NaN member: the old comparison answered NaN, which a sort reads
        // as equal, so it sat among the numbers; it now goes last.
        pinned(SortCompare::Number, vec![n(3.0), n(f64::NAN), n(1.0), n(2.0)], [&["3", "NaN", "1", "2"], &["1", "2", "3", "NaN"]], [&["3", "NaN", "2", "1"], &["3", "2", "1", "NaN"]]);
        // A number field a module hands back as the empty text (as a sheet
        // does for an empty cell) was compared as text, so it sat first; it
        // is read as the number it reads as, 0.
        pinned(SortCompare::Number, vec![n(3.0), s(""), n(-2.0), Js::Null, n(10.0)], [&["", "-2", "3", "10", "null"], &["-2", "", "3", "10", "null"]], [&["10", "3", "-2", "", "null"], &["10", "3", "", "-2", "null"]]);
        // A text member of a list of numbers was compared as text.
        pinned(SortCompare::Number, vec![n(10.0), s("9"), n(2.0)], [&["2", "10", "9"], &["2", "9", "10"]], [&["9", "10", "2"], &["10", "9", "2"]]);
        // Number members of a list of text were compared as numbers.
        pinned(SortCompare::Text, vec![s("b"), n(10.0), n(9.0), s("a")], [&["9", "10", "a", "b"], &["10", "9", "a", "b"]], [&["b", "a", "10", "9"], &["b", "a", "9", "10"]]);
        // Text that is no date sat in text order (`""` first, `"bad"` after
        // every date, so first when descending); it now goes last.
        pinned(SortCompare::Date, vec![s("2026-03-01"), s(""), s("2026-01-02"), Js::Null], [&["", "2026-01-02", "2026-03-01", "null"], &["2026-01-02", "2026-03-01", "", "null"]], [&["2026-03-01", "2026-01-02", "", "null"], &["2026-03-01", "2026-01-02", "", "null"]]);
        pinned(SortCompare::Date, vec![s("2026-03-01"), s("bad"), s("2026-01-02")], [&["2026-01-02", "2026-03-01", "bad"], &["2026-01-02", "2026-03-01", "bad"]], [&["bad", "2026-03-01", "2026-01-02"], &["2026-03-01", "2026-01-02", "bad"]]);
        // `2026-02-30` reads as no date.
        pinned(SortCompare::Date, vec![s("2026-03-01"), s("2026-02-30"), s("2026-02-28")], [&["2026-02-28", "2026-02-30", "2026-03-01"], &["2026-02-28", "2026-03-01", "2026-02-30"]], [&["2026-03-01", "2026-02-30", "2026-02-28"], &["2026-03-01", "2026-02-28", "2026-02-30"]]);
        // Date and times: a fraction of a second, an offset and a time
        // without seconds each order differently as text than as time.
        pinned(SortCompare::Datetime, vec![s("2026-01-01T10:00:00.5Z"), s("2026-01-01T10:00:00Z")], [&["2026-01-01T10:00:00.5Z", "2026-01-01T10:00:00Z"], &["2026-01-01T10:00:00Z", "2026-01-01T10:00:00.5Z"]], [&["2026-01-01T10:00:00Z", "2026-01-01T10:00:00.5Z"], &["2026-01-01T10:00:00.5Z", "2026-01-01T10:00:00Z"]]);
        pinned(SortCompare::Datetime, vec![s("2026-01-01T09:30:00+01:00"), s("2026-01-01T09:00:00Z")], [&["2026-01-01T09:00:00Z", "2026-01-01T09:30:00+01:00"], &["2026-01-01T09:30:00+01:00", "2026-01-01T09:00:00Z"]], [&["2026-01-01T09:30:00+01:00", "2026-01-01T09:00:00Z"], &["2026-01-01T09:00:00Z", "2026-01-01T09:30:00+01:00"]]);
        pinned(
            SortCompare::Datetime,
            vec![s("2026-01-01T10:00Z"), s("2026-01-01T10:00:00Z"), s("2026-01-01T09:59:59.999Z")],
            [&["2026-01-01T09:59:59.999Z", "2026-01-01T10:00:00Z", "2026-01-01T10:00Z"], &["2026-01-01T09:59:59.999Z", "2026-01-01T10:00Z", "2026-01-01T10:00:00Z"]],
            [&["2026-01-01T10:00Z", "2026-01-01T10:00:00Z", "2026-01-01T09:59:59.999Z"], &["2026-01-01T10:00Z", "2026-01-01T10:00:00Z", "2026-01-01T09:59:59.999Z"]],
        );
    }

    #[test]
    fn list_distinct_keeps_each_value_once_where_it_first_appears() {
        let list = |items: Vec<Js>| Js::array(items);
        let texts = |js: Js| match js {
            Js::Array(items) => items.items().iter().map(|v| v.to_js_string()).collect::<Vec<_>>(),
            other => panic!("not a list: {other:?}"),
        };
        assert_eq!(texts(call("list.distinct", vec![list(vec![s("b"), s("a"), s("b"), s("c"), s("a")])])), ["b", "a", "c"]);
        assert_eq!(texts(call("list.distinct", vec![list(vec![Js::Number(1.0), Js::Number(1.0), s("1")])])), ["1", "1"]);
        assert_eq!(texts(call("list.distinct", vec![Js::Null])), Vec::<String>::new());
    }

    #[test]
    fn a_dict_lists_its_keys_values_and_entries() {
        let mut dict = JsObject::new();
        dict.set("Tom".into(), Js::array(vec![s("a"), s("c")]));
        dict.set("Ann".into(), Js::array(vec![s("b")]));
        let dict = Js::object(dict);
        let keys = call("dict.keys", vec![dict.clone()]);
        assert_eq!(keys.to_js_string(), "Tom,Ann");
        assert_eq!(call("dict.values", vec![dict.clone()]).to_js_string(), "a,c,b");
        let Js::Array(entries) = call("dict.entries", vec![dict]) else { panic!("entries is a list") };
        let entries = entries.items();
        let Js::Object(first) = &entries[0] else { panic!("an entry is a dict") };
        assert_eq!(first.get("key").map(Js::to_js_string).as_deref(), Some("Tom"));
        assert_eq!(first.get("value").map(Js::to_js_string).as_deref(), Some("a,c"));
        assert_eq!(call("dict.keys", vec![Js::Null]).to_js_string(), "");
        assert!(apply_namespaced("dict.keys", &[s("x")], around()).is_err());
    }

    /// TEXT.PAIRS skips a member that is any object, as the TypeScript's
    /// `typeof value === 'object'` does: a file the engine holds and a record
    /// held as a value are objects; a file passed whole prints its opaque
    /// view.
    #[test]
    fn text_pairs_skips_every_object_member_as_typescript_does() {
        let file = crate::file::for_test(1, Some("h"), Some("a.pdf"));
        let mut record = JsObject::new();
        record.set("name".into(), Js::str("Acme"));
        record.set("deck".into(), file.clone());
        record.set("held".into(), crate::record::held(crate::bindings::Binding::Event));
        record.set("n".into(), Js::Number(2.0));
        assert_eq!(text(call("text.pairs", vec![Js::object(record)])), "name=Acme | n=2");
        assert_eq!(text(call("text.pairs", vec![file])), "name=a.pdf | handle=h");
    }

    fn text(value: Js) -> String {
        match value {
            Js::String(s) => s.into_string(),
            Js::Null => "<null>".into(),
            other => format!("<{other:?}>"),
        }
    }

    fn s(t: &str) -> Js {
        Js::str(t)
    }

    #[test]
    fn number_format_and_currency() {
        let n = |x: f64, style: &str| text(call("number.format", vec![Js::Number(x), s(style)]));
        assert_eq!(n(1_200_000.0, "compact"), "1.2M");
        assert_eq!(n(350_000.0, "compact"), "350K");
        assert_eq!(n(2_100_000_000.0, "compact"), "2.1B");
        assert_eq!(n(999.0, "compact"), "999");
        assert_eq!(n(999_950.0, "compact"), "1000K");
        assert_eq!(n(-1_250.0, "compact"), "-1.3K");
        assert_eq!(n(1_200_000.0, "grouped"), "1,200,000");
        assert_eq!(n(1234.5, "grouped"), "1,234.5");
        assert_eq!(n(1234.567, "grouped"), "1,234.57");
        assert_eq!(n(1e21, "grouped"), "999,999,999,999,999,900,000");
        assert_eq!(n(1.0, "other"), "<null>");
        assert_eq!(text(call("number.format", vec![s(" 12 "), s("compact")])), "12");
        assert_eq!(text(call("number.format", vec![s(""), s("compact")])), "<null>");
        let fig = |x: f64, code: Js| text(call("currency.format_figure", vec![Js::Number(x), code]));
        assert_eq!(fig(1_200_000.0, s("EUR")), "€1.2M");
        assert_eq!(fig(350_000.0, s(" usd ")), "$350K");
        assert_eq!(fig(1_200_000.0, s("CHF")), "1.2M CHF");
        assert_eq!(fig(-5.0, Js::Null), "-5");
        assert_eq!(fig(5.0, s("XYZ")), "5");
    }

    #[test]
    fn figures_read_as_the_regex_reads_them() {
        let num = |t: &str| call("currency.get_number_from_figure", vec![s(t)]);
        assert!(matches!(num("£1.2m"), Js::Number(n) if n == 1_200_000.0));
        assert!(matches!(num("raised 3,500 thousand"), Js::Number(n) if n == 3_500_000.0));
        assert!(matches!(num("2 billion"), Js::Number(n) if n == 2e9));
        assert!(matches!(num("5 constructor"), Js::Number(n) if n.is_nan()));
        assert!(matches!(num("7 widgets"), Js::Number(n) if n == 7.0));
        assert!(matches!(num("1."), Js::Number(n) if n == 1.0));
        assert!(matches!(num("none"), Js::Null));
        let code = |t: &str| text(call("currency.get_code_from_figure", vec![s(t)]));
        assert_eq!(code("£1.2m"), "GBP");
        assert_eq!(code("12 chf"), "CHF");
        assert_eq!(code("abcusd"), "USD");
        assert_eq!(code("xusd"), "<null>");
    }

    #[test]
    fn dates_parse_add_and_format() {
        let parse = |t: &str| text(call("date.parse", vec![s(t)]));
        assert_eq!(parse("12 March 2026"), "2026-03-12");
        assert_eq!(parse("March 12, 2026"), "2026-03-12");
        assert_eq!(parse("1st  Feb 2026"), "2026-02-01");
        assert_eq!(parse("2026/3/9"), "2026-03-09");
        assert_eq!(parse("2026-03-12T09:30Z"), "2026-03-12");
        assert_eq!(parse("2026-03-12 anything"), "2026-03-12");
        assert_eq!(parse("2026-02-29"), "<null>");
        assert_eq!(parse("0099-01-01"), "<null>");
        assert_eq!(parse("12/03/2026"), "<null>");
        assert_eq!(parse("31 Smarch 2026"), "<null>");
        assert_eq!(parse("2026-03-12T\nx"), "<null>");
        let add = |t: &str, d: f64| text(call("date.add_days", vec![s(t), Js::Number(d)]));
        assert_eq!(add("2026-03-12", 7.0), "2026-03-19");
        assert_eq!(add("2026-03-12", -12.9), "2026-02-28");
        assert!(matches!(
            apply_namespaced("date.add_days", &[s("2026-03-12"), Js::Number(1e9)], around()),
            Err(EvalError::Thrown { message, .. }) if message == "Invalid time value"
        ));
        let between = |a: Js, b: Js| call("date.days_between", vec![a, b]);
        let days = |a: &str, b: &str| match between(s(a), s(b)) {
            Js::Number(n) => n,
            other => panic!("{a} → {b}: {other:?}"),
        };
        assert_eq!(days("2026-03-12", "2026-03-26"), 14.0);
        assert_eq!(days("2026-03-26", "2026-03-12"), -14.0);
        assert_eq!(days("2026-03-12", "2026-03-12"), 0.0);
        assert!(days("2026-03-12", "2026-03-12").is_sign_positive());
        assert_eq!(days("2026-02-28", "2026-03-01"), 1.0);
        assert_eq!(days("2028-02-28", "2028-03-01"), 2.0);
        assert_eq!(days("2026-12-31", "2027-01-01"), 1.0);
        assert_eq!(days("1969-12-31", "1970-01-02"), 2.0);
        // A datetime is the date written at its start; time and offset are dropped.
        assert_eq!(days("2026-03-12", "2026-03-13T23:59:00Z"), 1.0);
        assert_eq!(days("2026-03-12T23:59:00Z", "2026-03-13T00:01:00Z"), 1.0);
        assert_eq!(days("2026-03-12T00:30+01:00", "2026-03-12"), 0.0);
        assert_eq!(days("2026-03-12 10:00", "2026-03-13"), 1.0);
        assert_eq!(days("12 March 2026", "2026-03-19"), 7.0);
        // `addDays` reads the same day out of the same text, so the two invert.
        assert_eq!(add("2026-03-12T00:30+01:00", 0.0), "2026-03-12");
        for start in ["2026-03-12", "2026-03-12T00:30+01:00", "2026-03-12T23:30:00-05:00", "12 March 2026"] {
            for d in [-400.0, -1.0, 0.0, 1.0, 14.0, 1000.0] {
                let later = text(call("date.add_days", vec![s(start), Js::Number(d)]));
                assert_eq!(days(start, &later), d, "{start} addDays {d}");
            }
        }
        assert!(matches!(between(Js::Null, s("2026-03-12")), Js::Null));
        assert!(matches!(between(s("2026-03-12"), Js::Undefined), Js::Null));
        assert!(matches!(between(s("someday"), s("2026-03-12")), Js::Null));
        let fmt = |v: Js, p: &str| text(call("date.format", vec![v, s(p)]));
        assert_eq!(fmt(s("2026-08-31"), "MMMM D, YYYY"), "August 31, 2026");
        assert_eq!(fmt(s("2026-08-31T07:05:09Z"), "ddd DD/MM/YY HH:mm:ss H m s"), "Mon 31/08/26 07:05:09 7 5 9");
        assert_eq!(fmt(s("2026-08-31"), "Day"), "<null>");
        assert_eq!(fmt(s("2026-08-31"), ""), "");
        assert_eq!(fmt(Js::Number(0.0), "dddd YYYY"), "Thursday 1970");
        let iso = |v: Js| text(call("date.format_iso", vec![v]));
        assert_eq!(iso(s("12 March 2026")), "2026-03-12T00:00:00.000Z");
        assert_eq!(iso(s("2026-03-12T09:30+01:00")), "2026-03-12T08:30:00.000Z");
        assert_eq!(iso(Js::Number(8.64e15 + 1.0)), "<null>");
        // A date-time with no offset is UTC; only ISO / RFC 3339 date-times
        // are read (a day its month lacks is none).
        assert_eq!(iso(s("2026-03-12T09:30")), "2026-03-12T09:30:00.000Z");
        assert_eq!(iso(s("2026-02-30T09:30")), "<null>");
        assert_eq!(text(call("date", vec![s("2026-03-12T23:30-02:00")])), "2026-03-13");
        assert_eq!(text(call("datetime", vec![s("2026-03-12")])), "2026-03-12T00:00:00.000Z");
        assert_eq!(text(call("date", vec![Js::Bool(true)])), "<null>");
    }

    #[test]
    fn text_members() {
        let slug = |t: &str| text(call("text.slug", vec![s(t)]));
        assert_eq!(slug("Acme Corp Ltd."), "acme-corp-ltd");
        assert_eq!(slug("--Hello,  World!--"), "hello-world");
        assert_eq!(slug("!!!"), "");
        assert_eq!(slug("Café Ünïcode ﬁ ½"), "cafe-unicode-fi-1-2");
        assert_eq!(slug("ΣΑΣ"), "");
        let mut record = JsObject::new();
        record.set("name".into(), s("Acme"));
        record.set("n".into(), Js::Number(1.5));
        record.set("gone".into(), Js::Undefined);
        record.set("nested".into(), Js::object(JsObject::new()));
        record.set("flag".into(), Js::Bool(false));
        let record = Js::object(record);
        assert_eq!(text(call("text.pairs", vec![record.clone()])), "name=Acme | n=1.5 | gone= | flag=false");
        assert_eq!(text(call("text.pairs", vec![record.clone(), s(", ")])), "name=Acme, n=1.5, gone=, flag=false");
        assert_eq!(text(call("text.pairs", vec![s("x")])), "<null>");
        assert_eq!(
            text(call("text.serialise", vec![record, s("JSON")])),
            "{\n  \"flag\": false,\n  \"gone\": null,\n  \"n\": 1.5,\n  \"name\": \"Acme\",\n  \"nested\": {}\n}"
        );
        let mut keyed = JsObject::new();
        keyed.set("b".into(), Js::Number(-0.0));
        keyed.set("10".into(), Js::Number(f64::NAN));
        keyed.set("9".into(), Js::array(vec![Js::Undefined]));
        assert_eq!(
            text(call("text.serialise", vec![Js::object(keyed), s("JSON")])),
            // Keys sorted as texts: "10" before "9".
            "{\n  \"10\": null,\n  \"9\": [\n    null\n  ],\n  \"b\": 0\n}"
        );
        assert_eq!(text(call("text.serialise", vec![Js::Undefined, s("JSON")])), "null");
        assert!(matches!(
            apply_namespaced("text.serialise", &[Js::Null, s("YAML")], around()),
            Err(EvalError::Thrown { message, .. }) if message == "TEXT.SERIALISE: unknown format \"YAML\""
        ));
        let rx = |args: Vec<Js>| text(call("text.regex_extract", args));
        assert_eq!(rx(vec![s("ref ABC-123"), s(r"([A-Z]+)-(\d+)")]), "ABC");
        assert_eq!(rx(vec![s("ref ABC-123"), s(r"([A-Z]+)-(\d+)"), Js::Number(2.0)]), "123");
        assert_eq!(rx(vec![s("ref ABC-123"), s(r"[A-Z]+-\d+")]), "ABC-123");
        assert_eq!(rx(vec![s("x"), s("(")]), "<null>");
        assert_eq!(rx(vec![s("b"), s("(a)|b"), Js::Number(1.0)]), "<null>");
        assert_eq!(rx(vec![s("abc"), s("b"), Js::Null]), "b");
    }

    #[test]
    fn datetime_at_names_the_instant_on_the_zones_wall_clock() {
        let at = |d: &str, t: &str, z: &str| apply_namespaced("datetime.at", &[s(d), s(t), s(z)], around());
        let text_at = |d: &str, t: &str, z: &str| text(at(d, t, z).unwrap());
        assert_eq!(text_at("2026-06-15", "07:00", "Europe/Berlin"), "2026-06-15T05:00:00.000Z");
        // A fall-back reading happens twice: the earlier. A spring-forward
        // gap: the transition itself.
        assert_eq!(text_at("2026-10-25", "02:30", "Europe/Berlin"), "2026-10-25T00:30:00.000Z");
        assert_eq!(text_at("2026-03-29", "02:30", "Europe/Berlin"), "2026-03-29T01:00:00.000Z");
        assert_eq!(text_at("12 March 2026", " 23:59 ", "Pacific/Kiritimati"), "2026-03-12T09:59:00.000Z");
        assert!(matches!(at("2026-06-15", "7:00", "UTC"), Err(EvalError::Thrown { message, .. }) if message.contains("'7:00' is not a time of day")));
        assert!(matches!(at("someday", "07:00", "UTC"), Err(EvalError::Thrown { message, .. }) if message.contains("'someday' is not a calendar date")));
        assert!(matches!(at("2026-06-15", "07:00", ""), Err(EvalError::Thrown { message, .. }) if message.contains("'' is not a recognised IANA time zone")));
        assert!(matches!(at("2026-06-15", "07:00", "UTC"), Ok(Js::String(_))));
        assert!(matches!(apply_namespaced("datetime.at", &[Js::Null, s("07:00"), s("UTC")], around()), Ok(Js::Null)));
    }

    #[test]
    fn url_host_as_whatwg_reads_it() {
        let host = |t: &str| text(call("url.host", vec![s(t)]));
        assert_eq!(host("https://WWW.Acme.com:8080/deals/1"), "www.acme.com");
        assert_eq!(host("acme.com:8080"), "acme.com");
        assert_eq!(host("www.Acme.com/x"), "www.acme.com");
        assert_eq!(host("not a url"), "<null>");
        assert_eq!(host("mailto:a@b.com"), "<null>");
        assert_eq!(host("joe@acme.com"), "<null>");
        assert_eq!(host("/deals/1"), "<null>");
        assert_eq!(host("localhost:8080"), "<null>");
        assert_eq!(host("http://@acme.com"), "acme.com");
        assert_eq!(host("http://:pw@acme.com"), "acme.com");
        assert_eq!(host("http://a@b@c.com"), "<null>");
        assert_eq!(host("http://acme.com:99999"), "<null>");
        assert_eq!(host("http://acme.com:99999999999999999999999"), "<null>");
        assert_eq!(host("http://acme.com:"), "acme.com");
        assert_eq!(host("http://acme.com:0080"), "acme.com");
        assert_eq!(host("http://acme.com:8a"), "<null>");
        // No `://`, and `http:` not followed by `//` reads as an opaque uri.
        assert_eq!(host("http:\\\\acme.com\\x"), "<null>");
        assert_eq!(host("http://\\acme.com\\x"), "acme.com");
        assert_eq!(host("https:///acme.com"), "acme.com");
        assert_eq!(host("http://a_b*c.com."), "a_b*c.com.");
        assert_eq!(host("foo bar://x"), "<null>");
        assert_eq!(host(""), "<null>");
        // The readings the environment's WHATWG parser owns.
        assert_eq!(host("http://127.1"), "127.0.0.1");
        assert_eq!(host("http://[::1]:80/"), "[::1]");
        assert_eq!(host("http://B\u{dc}cher.de"), "xn--bcher-kva.de");
        assert_eq!(host("file:///x"), "<null>");
        assert_eq!(host("git://Host/x"), "Host");
        assert_eq!(host("http://a%41.com"), "aa.com");
    }

    /// Rust's own tables (the toolchain's Unicode, 17 today), not Node's
    /// ICU (Unicode 16): a letter pair Unicode 17 added maps (U+A7D3 upper
    /// is U+A7D2; Node left it), and the final sigma reads Rust's cased and
    /// case-ignorable sets.
    #[test]
    fn case_mapping_follows_rusts_tables() {
        assert_eq!(text(call("upper", vec![s("ꟓ")])), "\u{A7D2}");
        assert_eq!(text(call("lower", vec![s("ΑΣ ʕ")])), "ας ʕ");
        assert_eq!(text(call("lower", vec![s("ΑΣʕ")])), "ΑΣʕ".to_lowercase());
        assert_eq!(text(call("lower", vec![s("AΣ\u{345}")])), "aς\u{345}");
    }

    #[test]
    fn flat_builtins() {
        assert_eq!(text(call("trim", vec![s("\u{85} x\u{a0}")])), "x");
        assert_eq!(text(call("trim", vec![s("\u{feff} x")])), "\u{feff} x");
        assert_eq!(text(call("upper", vec![s("straße")])), "STRASSE");
        assert_eq!(text(call("lower", vec![s("ΣΑΣ")])), "σας");
        assert!(matches!(call("length", vec![s("a😀")]), Js::Number(n) if n == 2.0));
        assert!(matches!(call("length", vec![Js::Null]), Js::Number(n) if n == 0.0));
        assert!(matches!(call("length", vec![Js::Number(-1.5)]), Js::Number(n) if n == 4.0));
        // Half away from zero (JavaScript went half toward +∞: -2).
        assert!(matches!(call("round", vec![s("-2.5")]), Js::Number(n) if n == -3.0));
        assert!(matches!(call("tonumber", vec![s("abc")]), Js::Null));
        assert!(matches!(call("tonumber", vec![s("")]), Js::Null));
        assert!(matches!(call("number", vec![s("  ")]), Js::Null));
        assert!(matches!(call("number", vec![s("")]), Js::Null));
        assert!(matches!(call("number", vec![s("0x10")]), Js::Null));
        assert_eq!(text(call("tostring", vec![Js::Number(1e21)])), "1e+21");
        assert_eq!(text(call("tostring", vec![Js::array(vec![Js::Number(1.0), Js::Null])])), "1,");
        let Js::Array(parts) = call("split", vec![s(" a, ,b ,"), Js::Null]) else { panic!("a list") };
        assert_eq!(parts.items().iter().map(|p| text(p.clone())).collect::<Vec<_>>(), ["a", "b"]);
        let Js::Array(chars) = call("split", vec![s("ab c"), s("")]) else { panic!("a list") };
        assert_eq!(chars.items().len(), 3);
        let Js::Array(chars) = call("split", vec![s("a😀"), s("")]) else { panic!("a list") };
        assert_eq!(chars.items().iter().map(|p| text(p.clone())).collect::<Vec<_>>(), ["a", "😀"]);
        let Js::Array(flat) = call("multi", vec![Js::Number(1.0), Js::Null, Js::array(vec![Js::Number(2.0), Js::Undefined])]) else {
            panic!("a list")
        };
        assert_eq!(flat.items().len(), 2);
        assert!(matches!(call("isnull", vec![]), Js::Bool(true)));
    }

    #[test]
    fn the_new_conversions_answer_todays_values() {
        same(call("number.to_text", vec![Js::Number(2.0)]), s("2"));
        same(call("number.to_text", vec![Js::Number(1.5)]), s("1.5"));
        same(call("number.to_text", vec![Js::Number(1e21)]), s("1e+21"));
        same(call("number.to_text", vec![Js::Null]), Js::Null);
        same(call("number.to_text", vec![Js::Undefined]), Js::Null);
        same(call("boolean.to_text", vec![Js::Bool(true)]), s("true"));
        same(call("boolean.to_text", vec![Js::Bool(false)]), s("false"));
        same(call("boolean.to_text", vec![Js::Null]), Js::Null);
        same(call("datetime.parse", vec![s("2026-03-12T10:00:00+01:00")]), s("2026-03-12T09:00:00.000Z"));
        same(call("datetime.parse", vec![s("12 March 2026")]), s("2026-03-12T00:00:00.000Z"));
        same(call("datetime.parse", vec![s("2026-03-12T10:00")]), s("2026-03-12T10:00:00.000Z"));
        same(call("datetime.parse", vec![s("soon")]), Js::Null);
        same(call("datetime.parse", vec![Js::Null]), Js::Null);
        same(call("datetime.to_date", vec![s("2026-03-12T23:30:00-05:00")]), s("2026-03-13"));
        same(call("datetime.to_date", vec![Js::Null]), Js::Null);
        same(call("datetime.format", vec![s("2026-03-12T23:30:00-05:00"), s("YYYY-MM-DD HH:mm")]), s("2026-03-13 04:30"));
        same(call("datetime.format", vec![Js::Null, s("YYYY")]), Js::Null);
    }

    /// A module that hands back another type than it declared: each new
    /// function reads it as its family does. A number as `+` reads an
    /// operand (`Number.sum`, `Number.toPrecision`), a boolean as `!!x`,
    /// a date and time as the old `Date.from` and `Date.format` read one.
    #[test]
    fn a_wrong_type_at_run_time_is_read_as_the_family_reads_it() {
        same(call("number.to_text", vec![s("7")]), s("7"));
        same(call("number.to_text", vec![s("x")]), s("NaN"));
        same(call("number.to_text", vec![Js::Bool(true)]), s("1"));
        same(call("boolean.to_text", vec![Js::Number(0.0)]), s("false"));
        same(call("boolean.to_text", vec![s("no")]), s("true"));
        same(call("datetime.parse", vec![Js::Number(0.0)]), s("1970-01-01T00:00:00.000Z"));
        same(call("datetime.to_date", vec![s("soon")]), Js::Null);
        same(call("datetime.to_date", vec![s("2026-03-12")]), s("2026-03-12"));
        same(call("datetime.format", vec![s("soon"), s("YYYY")]), Js::Null);
    }

    /// `Number.toText` writes what `"${n}"` writes, for every number: the
    /// interpolation part's own `to_text`.
    #[test]
    fn number_to_text_is_what_interpolation_writes() {
        for n in [2.0, 1.5, -0.0, 0.0, 1e21, 1e-7, 0.1 + 0.2, 123456789.125, 5.0, -3.25, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE, 5e-324] {
            let interpolated = Js::Number(n).to_text().unwrap();
            same(call("number.to_text", vec![Js::Number(n)]), s(&interpolated));
        }
        same(call("number.to_text", vec![Js::Number(-0.0)]), s("0"));
        same(call("number.to_text", vec![Js::Number(0.1 + 0.2)]), s("0.30000000000000004"));
        same(call("number.to_text", vec![Js::Number(5.0)]), s("5"));
        same(call("number.to_text", vec![Js::Number(f64::NAN)]), s("NaN"));
        for b in [true, false] {
            same(call("boolean.to_text", vec![Js::Bool(b)]), s(&Js::Bool(b).to_text().unwrap()));
        }
    }

    /// The retired `Text.from` (`tostring`) is rewritten by what it is
    /// given (0.17). Each rewrite the upgrade makes unasked answers what the
    /// old call answered, present or absent, for the values the type holds;
    /// those of a date (for a date field holding the empty text), of a number
    /// and of a boolean (for a field holding the empty text), and of a date
    /// and time (in UTC) do not, so they wait for `--all`. Only text is
    /// itself, whatever it holds.
    #[test]
    fn text_from_and_each_rewrite_answer_alike() {
        let old = |v: Js| call("tostring", vec![v]);
        for n in [2.0, -0.0, 1e21, 0.1 + 0.2, f64::NAN] {
            same(call("number.to_text", vec![Js::Number(n)]), old(Js::Number(n)));
        }
        for b in [true, false] {
            same(call("boolean.to_text", vec![Js::Bool(b)]), old(Js::Bool(b)));
        }
        // A date is held as its ten characters; text is itself.
        for d in ["2026-03-12", "1999-12-31", "2024-02-29"] {
            same(call("date.format", vec![s(d), s("YYYY-MM-DD")]), old(s(d)));
        }
        for t in ["a", "", "é😀"] {
            same(s(t), old(s(t)));
        }
        // Absent in, absent out, for every rewrite and the old call alike.
        for absent in [Js::Null, Js::Undefined] {
            same(old(absent.clone()), Js::Null);
            same(call("number.to_text", vec![absent.clone()]), Js::Null);
            same(call("boolean.to_text", vec![absent.clone()]), Js::Null);
            same(call("date.format", vec![absent.clone(), s("YYYY-MM-DD")]), Js::Null);
            same(call("date.format_iso", vec![absent.clone()]), Js::Null);
        }
        // A number or boolean field a module hands back as the empty text
        // (as a sheet does for an empty cell): the old call wrote it as that
        // text, the rewrites read it as a number (0) and a boolean (false).
        // So the rewrites of a number and of a boolean are made only with
        // `--all`.
        same(old(s("")), s(""));
        same(call("number.to_text", vec![s("")]), s("0"));
        same(call("boolean.to_text", vec![s("")]), s("false"));
        // Unsafe, pinned: a date and time is written in UTC, where the old
        // call kept the text as it was held. A date a module hands back with
        // a time on it differs the same way (the rewrite reads its UTC day),
        // which the checker cannot see: it types the field a date.
        same(old(s("2026-03-12T23:30:00-05:00")), s("2026-03-12T23:30:00-05:00"));
        same(call("date.format_iso", vec![s("2026-03-12T23:30:00-05:00")]), s("2026-03-13T04:30:00.000Z"));
        same(call("date.format", vec![s("2026-03-12T23:30:00-05:00"), s("YYYY-MM-DD")]), s("2026-03-13"));
        // A date field holding the empty text (embed::empty_date: a module
        // that hands it on is read as held): the old call wrote it as the
        // empty text, the rewrite answers absent. So the rewrite of a date
        // as text, the join of dates and the typed date sort are made only
        // with `--all`.
        same(old(s("")), s(""));
        same(call("date.format", vec![s(""), s("YYYY-MM-DD")]), Js::Null);
        // The join of dates: the text wrote the empty member as empty text
        // (the comma stays), the join of the dates as text skips the absent
        // answer.
        let held = || Js::array(vec![s("2026-03-12"), s("")]);
        let as_text = Js::array(match held() {
            Js::Array(items) => items.items().iter().map(|d| call("date.format", vec![d.clone(), s("YYYY-MM-DD")])).collect(),
            other => panic!("not a list: {other:?}"),
        });
        same(call("tostring", vec![held()]), s("2026-03-12,"));
        // `Text.join` skips an absent member (eval's join: the non nullish
        // members, joined).
        let joined = match as_text {
            Js::Array(items) => items.items().iter().filter(|m| !m.is_nullish()).map(|m| m.to_js_string()).collect::<Vec<_>>().join(","),
            other => panic!("not a list: {other:?}"),
        };
        assert_eq!(joined, "2026-03-12");
        // The sorts: the empty text sat first ascending, and goes after every
        // date (pinned in the_old_sort_and_the_typed_sort_differ_on_these).
        let (old_order, new_order) = both_ways(SortCompare::Date, vec![s("2026-03-01"), s(""), s("2026-01-02")])[0].clone();
        assert_eq!((old_order, new_order), (vec!["".to_string(), "2026-01-02".into(), "2026-03-01".into()], vec!["2026-01-02".to_string(), "2026-03-01".into(), "".into()]));
    }

    /// `fail`'s message and `File.from`'s content are written as the old
    /// `Text.from` wrote them (`to_js_string`), so writing a number or a
    /// boolean as text first changes no message and no file.
    #[test]
    fn a_failure_and_a_file_write_a_value_as_its_conversion_does() {
        for n in [2.0, 1.5, 1e21] {
            same(s(&Js::Number(n).to_js_string()), call("number.to_text", vec![Js::Number(n)]));
        }
        for b in [true, false] {
            same(s(&Js::Bool(b).to_js_string()), call("boolean.to_text", vec![Js::Bool(b)]));
        }
    }

    /// `DateTime.toIso` answers text (0.17), so the retired `Text.from` of
    /// it is the value itself, rewritten unasked: the old call answers what
    /// the rewrite does, present or absent.
    #[test]
    fn text_from_of_a_date_and_time_s_iso_text_is_that_text() {
        for t in ["2026-03-12T23:30:00-05:00", "2026-03-12T10:00:00Z", "2026-03-12 10:00", "2026-03-12"] {
            let iso = call("date.format_iso", vec![s(t)]);
            same(call("tostring", vec![iso.clone()]), iso);
        }
        for absent in [Js::Null, Js::Undefined] {
            same(call("tostring", vec![call("date.format_iso", vec![absent.clone()])]), call("date.format_iso", vec![absent]));
        }
    }

    /// `File.from(Text.from(stamp), "text")` ends, under `--all`, as
    /// `File.from(DateTime.toIso(stamp), "text")`. The file keeps its time,
    /// but not its text: the old file held the text as the run held it (its
    /// offset and precision), the new one holds it in UTC. A file's content
    /// is its value's text, empty for an absent one (`render_file`).
    #[test]
    fn a_file_of_a_date_and_time_keeps_its_time_and_is_written_in_utc() {
        let content = |v: Js| if v.is_nullish() { String::new() } else { v.to_js_string() };
        let held = "2026-03-12T23:30:00-05:00";
        assert_eq!(content(call("tostring", vec![s(held)])), held);
        assert_eq!(content(call("date.format_iso", vec![s(held)])), "2026-03-13T04:30:00.000Z");
        // The same instant both ways: the old file's text read as a date and
        // time is the new file's.
        same(call("date.format_iso", vec![s(&content(call("tostring", vec![s(held)])))]), s(&content(call("date.format_iso", vec![s(held)]))));
        for absent in [Js::Null, Js::Undefined] {
            assert_eq!(content(call("tostring", vec![absent.clone()])), content(call("date.format_iso", vec![absent])));
        }
    }

    /// Each new conversion is an evaluation the engine had: the upgrade's
    /// unasked rewrites rest on this, not on reading.
    #[test]
    fn each_new_conversion_is_the_old_evaluation() {
        for n in [2.0, 1.5, -0.0, 1e21, 1e-7, 123456789.125, f64::NAN] {
            same(call("number.to_text", vec![Js::Number(n)]), call("tostring", vec![Js::Number(n)]));
        }
        for b in [true, false] {
            same(call("boolean.to_text", vec![Js::Bool(b)]), call("tostring", vec![Js::Bool(b)]));
        }
        let texts = [
            "2026-03-12",
            "12 March 2026",
            "March 12, 2026",
            "2026/03/12",
            "2026-03-12T23:30:00-05:00",
            "2026-03-12T10:00",
            "2026-03-12 10:00:30+01:00",
            "2026-03-12T10:00:00.5Z",
            " 2026-03-12T10:00:00Z ",
            "2026-02-30T09:30",
            "12/03/2026",
            "soon",
            "",
        ];
        let values = texts.iter().map(|t| s(t)).chain([Js::Number(0.0), Js::Number(1.7e12), Js::Number(8.64e15 + 1.0), Js::Bool(true), Js::Null, Js::Undefined]);
        for value in values {
            let parsed = call("datetime.parse", vec![value.clone()]);
            same(parsed.clone(), call("datetime", vec![value.clone()]));
            same(call("datetime.to_date", vec![parsed.clone()]), call("date", vec![value.clone()]));
            same(call("datetime.to_date", vec![value.clone()]), call("date", vec![value.clone()]));
            same(call("datetime.format", vec![parsed, s("YYYY-MM-DD HH:mm")]), call("date.format", vec![value.clone(), s("YYYY-MM-DD HH:mm")]));
            same(call("datetime.format", vec![value.clone(), s("dddd D MMMM YYYY H:m:s")]), call("date.format", vec![value, s("dddd D MMMM YYYY H:m:s")]));
        }
    }

    /// What `DateTime.toDate` and `DateTime.format` read a date and time
    /// with (the old `Date.from` and `Date.format` reading) and what the date
    /// and time folds and sorts read one with (`order_limit::member_instant`)
    /// agree on every text a date and time is held as: ISO 8601 with an
    /// offset or none, with or without milliseconds.
    #[test]
    fn a_date_and_time_is_one_instant_to_every_reader() {
        for t in [
            "2026-03-12T23:30:00-05:00",
            "2026-03-12T10:00:00.000Z",
            "2026-03-12T10:00:00Z",
            "2026-03-12T10:00",
            "2026-03-12T10:00:00.5+01:00",
            "1969-12-31T23:59:59.999Z",
            "2026-03-12 23:30:00-05:00",
            "2026-03-12 10:00:00.5+01:00",
            "2026-03-12 10:00",
            "2026-03-12t10:00:30z",
            "2026-03-12 10:00:30+01",
            "2026-03-12 10:00:30-08",
            "2026-03-12 10:00:30.123456+01",
            "2026-03-12T10:00:30+01",
            "2026-03-12 10:00:30+05:30",
        ] {
            let read = coerce_to_datetime(&s(t)).map(|(_, ms)| ms);
            assert_eq!(read, crate::order_limit::member_instant(&s(t)), "{t}");
            assert!(read.is_some(), "{t}");
        }
    }

    /// A date and time is read alike whether a space, a `T` or a `t` parts
    /// the date from the time (RFC 3339 allows each; Postgres writes the
    /// space): by every reader of a date and time, and every reader of a
    /// date takes the date written at its start. A text whose time does not
    /// read (two spaces, words) is what it was: its
    /// date alone to the readers that read a date out of any text, and no
    /// instant to the folds, sorts and comparisons.
    #[test]
    fn a_space_or_a_t_parts_a_date_from_its_time_for_every_reader() {
        let shown = |v: Js| if v.is_nullish() { "-".to_string() } else { v.to_js_string() };
        let instant = |t: &str| crate::order_limit::member_instant(&s(t)).map_or("-".to_string(), js_date::to_iso_string);
        let at = |t: &str| apply_namespaced("datetime.at", &[s(t), s("07:00"), s("Europe/Berlin")], around()).map_or("fails".to_string(), shown);
        let readings = |t: &str| {
            [
                shown(call("datetime.parse", vec![s(t)])),
                shown(call("datetime.to_date", vec![s(t)])),
                shown(call("datetime.format", vec![s(t), s("YYYY-MM-DD HH:mm")])),
                shown(call("date.format_iso", vec![s(t)])),
                shown(call("date.parse", vec![s(t)])),
                shown(call("date.format", vec![s(t), s("YYYY-MM-DD HH:mm")])),
                instant(t),
                shown(call("date.days_between", vec![s("2026-03-10"), s(t)])),
                at(t),
            ]
        };
        let nine = ["2026-03-12T09:00:30.000Z", "2026-03-12", "2026-03-12 09:00", "2026-03-12T09:00:30.000Z", "2026-03-12", "2026-03-12 09:00", "2026-03-12T09:00:30.000Z", "2", "2026-03-12T06:00:00.000Z"];
        let ten = ["2026-03-12T10:00:30.000Z", "2026-03-12", "2026-03-12 10:00", "2026-03-12T10:00:30.000Z", "2026-03-12", "2026-03-12 10:00", "2026-03-12T10:00:30.000Z", "2", "2026-03-12T06:00:00.000Z"];
        let ten_sharp = ["2026-03-12T10:00:00.000Z", "2026-03-12", "2026-03-12 10:00", "2026-03-12T10:00:00.000Z", "2026-03-12", "2026-03-12 10:00", "2026-03-12T10:00:00.000Z", "2", "2026-03-12T06:00:00.000Z"];
        let date_only = |instant: &'static str| ["2026-03-12T00:00:00.000Z", "2026-03-12", "2026-03-12 00:00", "2026-03-12T00:00:00.000Z", "2026-03-12", "2026-03-12 00:00", instant, "2", "2026-03-12T06:00:00.000Z"];
        let with_instant = |instant: &'static str, to_date: &'static str, minute: &'static str| [instant, to_date, minute, instant, "2026-03-12", minute, instant, "2", "2026-03-12T06:00:00.000Z"];
        let nine_and_a_half = with_instant("2026-03-12T09:00:30.500Z", "2026-03-12", "2026-03-12 09:00");
        let nine_and_123 = with_instant("2026-03-12T09:00:30.123Z", "2026-03-12", "2026-03-12 09:00");
        let eighteen = with_instant("2026-03-12T18:00:30.000Z", "2026-03-12", "2026-03-12 18:00");
        let half_past_four = with_instant("2026-03-12T04:30:30.000Z", "2026-03-12", "2026-03-12 04:30");
        let table: [(&str, [&str; 9]); 16] = [
            ("2026-03-12T10:00:30+01:00", nine),
            ("2026-03-12 10:00:30+01:00", nine),
            ("2026-03-12t10:00:30+01:00", nine),
            ("2026-03-12 10:00:30", ten),
            ("2026-03-12t10:00:30z", ten),
            ("2026-03-12 10:00", ten_sharp),
            ("2026-03-12", date_only("2026-03-12T00:00:00.000Z")),
            ("2026-03-12 10:00:30+01", nine),
            ("2026-03-12T10:00:30+01", nine),
            ("2026-03-12 10:00:30.5+01", nine_and_a_half),
            ("2026-03-12 10:00:30.123456+01", nine_and_123),
            ("2026-03-12 10:00:30-08", eighteen),
            ("2026-03-12 10:00:30+05:30", half_past_four),
            ("2026-03-12  10:00:30Z", date_only("-")),
            ("2026-03-12 ", date_only("-")),
            ("2026-03-12 garbage", date_only("-")),
        ];
        for (t, expected) in table {
            assert_eq!(readings(t), expected.map(String::from), "{t:?}");
        }
        // What the `T` form does not read stays unread: a `T` or `t` before
        // words is no date.
        assert_eq!(readings("2026-03-12tgarbage")[..7], ["-", "-", "-", "-", "-", "-", "-"]);
        assert_eq!(readings("2026-03-12Tgarbage")[..4], ["-", "-", "-", "-"]);
    }
}
