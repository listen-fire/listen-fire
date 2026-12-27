//! The list built-ins modelled on Gleam's `list` that never look inside
//! their members (plans/next-release-2026-12-26/BUILTINS-PLAN.md, 1.4 and
//! 1.5): each answers a type worked out from the list it is given, as
//! TypeScript types `take<T>(xs: T[], n: number): T[]`, never per member type.
//!
//! One place knows each function's answer, which arguments it reads by the
//! place of their members (so a list in no order is refused there), and which
//! argument is a whole number.

use std::rc::Rc;

use super::field::{CollectionOrder, Ty, TupleRest, collection_element_of, collection_order_of, list_of, maybe_absent, strip_absent, value_union};

/// The arguments of `function` read by the place of their members: a list in
/// no order has no member in the first place, so these refuse one
/// (`MOV_FOLD_NEEDS_ORDER`). The rest take any list.
pub fn read_by_place(function: &str) -> &'static [usize] {
    match function {
        "list.take" | "list.drop" | "list.rest" | "list.reverse" | "list.split" | "list.unzip" | "list.transpose" | "list.interleave" | "list.intersperse" | "list.window" | "list.window_by2"
        | "list.sized_chunk" | "list.key_find" | "list.key_pop" | "list.key_set" => &[0],
        "list.zip" | "list.strict_zip" => &[0, 1],
        _ => &[],
    }
}

/// The arguments whose order the answer of `function` keeps (none for a list
/// it builds from a value); `None` where it is not one of these functions.
pub fn answer_order_of(function: &str) -> Option<&'static [usize]> {
    match function {
        // A shuffle's answer is in the order it drew, whatever its list's.
        "list.repeat" | "list.shuffle" => Some(&[]),
        "list.zip" | "list.strict_zip" => Some(&[0, 1]),
        "list.take" | "list.drop" | "list.rest" | "list.reverse" | "list.split" | "list.unzip" | "list.transpose" | "list.interleave" | "list.intersperse" | "list.window" | "list.window_by2"
        | "list.sized_chunk" | "list.combinations" | "list.combination_pairs" | "list.permutations" | "list.flat" | "list.key_filter" | "list.key_pop" | "list.key_set" => Some(&[0]),
        _ => None,
    }
}

/// The arguments of `function` that are a count, a size or a position: whole
/// numbers, so a literal with a fraction is refused where it is written.
pub fn whole_number_args(function: &str) -> &'static [usize] {
    match function {
        "list.take" | "list.drop" | "list.split" | "list.window" | "list.sized_chunk" | "list.repeat" | "list.combinations" | "list.sample" => &[1],
        _ => &[],
    }
}

/// The values `function` compares with `==`, which takes plain values as
/// `List.distinct` does: a `key*` function's key and the key of each pair it
/// is given. Each is the type of what is compared, beside what it is.
pub fn compared_with_eq(function: &str, args: &[Option<Ty>]) -> Vec<(Ty, &'static str)> {
    if !takes_pairs(function) {
        return Vec::new();
    }
    let given = |i: usize| args.get(i).and_then(Option::as_ref);
    let pair_key = given(0).and_then(pair_of).and_then(|pair| pair_slots(&pair)).and_then(|(key, _)| key);
    [given(1).cloned().map(|key| (key, "the key")), pair_key.map(|key| (key, "the key of a pair"))].into_iter().flatten().collect()
}

/// The functions whose first argument is a list of pairs.
pub fn takes_pairs(function: &str) -> bool {
    matches!(function, "list.key_find" | "list.key_filter" | "list.key_pop" | "list.key_set")
}

/// The pair a `key*` function's list holds. Pairs written in place keep
/// each place's own type, `[text, number]`, as TypeScript types a literal
/// handed to a parameter of pairs; only a list of anything else is read by
/// its one member type.
fn pair_of(pairs: &Ty) -> Option<Ty> {
    let Ty::Tuple { of, rest: None } = strip_absent(pairs) else { return collection_element_of(pairs) };
    let places: Option<Vec<(Ty, Ty)>> = of
        .iter()
        .map(|member| match member.as_ref().map(strip_absent) {
            Some(Ty::Tuple { of, rest: None }) if of.len() == 2 => Some((of[0].clone()?, of[1].clone()?)),
            _ => None,
        })
        .collect();
    let Some(places) = places.filter(|places| !places.is_empty()) else { return collection_element_of(pairs) };
    let (keys, values): (Vec<Ty>, Vec<Ty>) = places.into_iter().unzip();
    Some(Ty::Tuple { of: Rc::new(vec![value_union(&keys), value_union(&values)]), rest: None })
}

/// What a list function answers, from the types of its arguments; `None`
/// where it is not one of them, or what it is given cannot be read.
pub fn answer_type(function: &str, args: &[Option<Ty>]) -> Option<Option<Ty>> {
    let given = |i: usize| args.get(i).and_then(Option::as_ref);
    let members = |i: usize| given(i).and_then(collection_element_of);
    let pairs = || given(0).and_then(pair_of);
    let order = |i: usize| collection_order_of(given(i));
    let tuple = |slots: Vec<Option<Ty>>| Ty::Tuple { of: Rc::new(slots), rest: None };
    let pair = |a: Ty, b: Ty| tuple(vec![Some(a), Some(b)]);
    Some(match function {
        "list.take" | "list.drop" | "list.reverse" => members(0).map(|of| list_of(of, order(0))),
        "list.rest" => members(0).map(|of| maybe_absent(list_of(of, order(0)))),
        "list.split" => members(0).map(|of| {
            let list = list_of(of, order(0));
            pair(list.clone(), list)
        }),
        "list.zip" | "list.strict_zip" => {
            let (a, b) = (members(0)?, members(1)?);
            let together = list_of(pair(a, b), joined_order(order(0), order(1)));
            Some(if function == "list.zip" { together } else { maybe_absent(together) })
        }
        "list.unzip" => {
            let (a, b) = pair_slots(&members(0)?)?;
            Some(pair(list_of(a?, order(0)), list_of(b?, order(0))))
        }
        "list.transpose" => collection_element_of(&members(0)?).map(|of| list_of(list_of(of, order(0)), order(0))),
        "list.interleave" | "list.flat" => collection_element_of(&members(0)?).map(|of| list_of(of, order(0))),
        "list.intersperse" => {
            let of = members(0)?;
            let of = match given(1) {
                Some(between) => value_union(&[of.clone(), between.clone()]).unwrap_or(of),
                None => of,
            };
            Some(list_of(of, order(0)))
        }
        "list.window" | "list.sized_chunk" | "list.combinations" | "list.permutations" => members(0).map(|of| list_of(list_of(of, order(0)), order(0))),
        "list.window_by2" | "list.combination_pairs" => members(0).map(|of| list_of(pair(of.clone(), of), order(0))),
        // A built list is in the order it was built.
        "list.repeat" => given(0).map(|value| list_of(value.clone(), CollectionOrder::Ordered)),
        "list.shuffle" => members(0).map(|of| list_of(of, CollectionOrder::Ordered)),
        "list.sample" => members(0).map(|of| list_of(of, CollectionOrder::Unordered)),
        "list.key_find" => value_of_pairs(&pairs()?).map(maybe_absent),
        "list.key_filter" => value_of_pairs(&pairs()?).map(|of| list_of(of, order(0))),
        "list.key_pop" => {
            let element = pairs()?;
            let value = value_of_pairs(&element)?;
            Some(maybe_absent(pair(value, list_of(element, order(0)))))
        }
        "list.key_set" => {
            let (key, value) = pair_slots(&pairs()?)?;
            let (key, value) = (value_union(&[key?, given(1)?.clone()])?, value_union(&[value?, given(2)?.clone()])?);
            Some(list_of(pair(key, value), order(0)))
        }
        _ => return None,
    })
}

/// A list built from two is in no order if either is.
fn joined_order(a: CollectionOrder, b: CollectionOrder) -> CollectionOrder {
    if a == CollectionOrder::Unordered || b == CollectionOrder::Unordered { CollectionOrder::Unordered } else { CollectionOrder::Ordered }
}

/// What a pair holds in its first and second place: a tuple's two slots, or
/// the one type a list of two members of a kind holds.
pub(crate) fn pair_slots(pair: &Ty) -> Option<(Option<Ty>, Option<Ty>)> {
    match strip_absent(pair) {
        Ty::Tuple { of, rest } => {
            let at = |i: usize| match of.get(i) {
                Some(slot) => slot.clone(),
                None => rest.as_ref().and_then(|TupleRest { of, .. }| of.as_deref().cloned()),
            };
            (of.len() >= 2 || rest.is_some()).then(|| (at(0), at(1)))
        }
        Ty::List { of, .. } => Some((Some((**of).clone()), Some((**of).clone()))),
        _ => None,
    }
}

fn value_of_pairs(pair: &Ty) -> Option<Ty> {
    pair_slots(pair)?.1
}
