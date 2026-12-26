//! The list built ins modelled on Gleam's `list` that never look inside
//! their members (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 2).
//! A list that is absent is an empty one. Where Gleam answers an error the
//! answer is absent; a count, a size or a place that is no whole number, and
//! a window or a chunk of a size below 1, fail the run naming the argument.
//! A function whose answer can grow far past its list (`permutations`,
//! `combinations`, `repeat`) checks the size of its answer against the
//! host's collection limit before it builds it.

use crate::eval::EvalError;
use crate::js::Js;
use crate::limits::{LimitExceeded, Limits};
use movement_parser::lowering::expression::FilterOperator;

pub(crate) fn members(list: &Js, call: &str) -> Result<Vec<Js>, EvalError> {
    match list {
        Js::Undefined | Js::Null => Ok(Vec::new()),
        Js::Array(members) => Ok(members.items().clone()),
        other => Err(EvalError::engine("MOVENG_RUNTIME", format!("{call} takes a list, and this is {} — the checker should have caught this", other.type_of()))),
    }
}

/// A count, size or place: a whole number, clamped to what a list can hold.
pub(crate) fn whole(value: &Js, call: &str, what: &str) -> Result<i64, EvalError> {
    let x = if value.is_nullish() { f64::NAN } else { value.to_number() };
    if x.is_nan() || x.is_infinite() || x.fract() != 0.0 {
        let given = if value.is_nullish() { "absent".to_string() } else { value.to_js_string() };
        return Err(EvalError::error(format!("{call}'s {what} must be a whole number, and this is {given}")));
    }
    Ok(x.clamp(-9e15, 9e15) as i64)
}

/// A size of at least 1: a window or a chunk of none is no window.
fn size_of_at_least_one(value: &Js, call: &str) -> Result<usize, EvalError> {
    let size = whole(value, call, "size")?;
    if size < 1 {
        return Err(EvalError::error(format!("{call}'s size must be a whole number of at least 1, and this is {size}")));
    }
    Ok(size as usize)
}

fn list(items: Vec<Js>) -> Js {
    Js::array(items)
}

fn pair(first: Js, second: Js) -> Js {
    Js::array(vec![first, second])
}

/// `==`, as `List.distinct` and `List.includes` read it: a record by its
/// identity, anything else by its value.
pub(crate) fn same(left: &Js, right: &Js) -> Result<bool, EvalError> {
    match crate::record::compare_records(left, FilterOperator::Eq, right)? {
        Some(same) => Ok(same),
        None => crate::filter::compare_values(left, FilterOperator::Eq, right),
    }
}

/// What a pair holds in its first and second place.
fn parts(pair: &Js, call: &str) -> Result<(Js, Js), EvalError> {
    let parts = members(pair, call)?;
    Ok((parts.first().cloned().unwrap_or(Js::Null), parts.get(1).cloned().unwrap_or(Js::Null)))
}

/// The answer's size, held to the collection limit before anything is built.
fn within_limit(call: &str, size: u128, limits: &Limits) -> Result<(), EvalError> {
    if size > limits.max_collection_items as u128 {
        return Err(EvalError::Limit(LimitExceeded::built_list(call, size, limits.max_collection_items)));
    }
    Ok(())
}

pub fn take(list_: &Js, count: &Js) -> Result<Js, EvalError> {
    let items = members(list_, "List.take")?;
    let count = whole(count, "List.take", "count")?.clamp(0, items.len() as i64) as usize;
    Ok(list(items[..count].to_vec()))
}

pub fn drop(list_: &Js, count: &Js) -> Result<Js, EvalError> {
    let items = members(list_, "List.drop")?;
    let count = whole(count, "List.drop", "count")?.clamp(0, items.len() as i64) as usize;
    Ok(list(items[count..].to_vec()))
}

pub fn rest(list_: &Js) -> Result<Js, EvalError> {
    let items = members(list_, "List.rest")?;
    Ok(if items.is_empty() { Js::Null } else { list(items[1..].to_vec()) })
}

pub fn reverse(list_: &Js) -> Result<Js, EvalError> {
    let mut items = members(list_, "List.reverse")?;
    items.reverse();
    Ok(list(items))
}

pub fn split(list_: &Js, at: &Js) -> Result<Js, EvalError> {
    let items = members(list_, "List.split")?;
    let at = whole(at, "List.split", "place")?.clamp(0, items.len() as i64) as usize;
    Ok(pair(list(items[..at].to_vec()), list(items[at..].to_vec())))
}

pub fn zip(a: &Js, b: &Js) -> Result<Js, EvalError> {
    let (a, b) = (members(a, "List.zip")?, members(b, "List.zip")?);
    Ok(list(a.into_iter().zip(b).map(|(x, y)| pair(x, y)).collect()))
}

pub fn strict_zip(a: &Js, b: &Js) -> Result<Js, EvalError> {
    let (first, second) = (members(a, "List.strictZip")?, members(b, "List.strictZip")?);
    if first.len() != second.len() {
        return Ok(Js::Null);
    }
    zip(a, b)
}

pub fn unzip(pairs: &Js) -> Result<Js, EvalError> {
    let (mut firsts, mut seconds) = (Vec::new(), Vec::new());
    for each in members(pairs, "List.unzip")? {
        let (first, second) = parts(&each, "List.unzip")?;
        firsts.push(first);
        seconds.push(second);
    }
    Ok(pair(list(firsts), list(seconds)))
}

/// The rows of a list of lists. An absent row has nothing in it.
fn rows(lists: &Js, call: &str) -> Result<Vec<Vec<Js>>, EvalError> {
    members(lists, call)?.iter().map(|row| members(row, call)).collect()
}

pub fn transpose(lists: &Js) -> Result<Js, EvalError> {
    let rows = rows(lists, "List.transpose")?;
    let widest = rows.iter().map(Vec::len).max().unwrap_or(0);
    Ok(list((0..widest).map(|column| list(rows.iter().filter_map(|row| row.get(column).cloned()).collect())).collect()))
}

pub fn interleave(lists: &Js) -> Result<Js, EvalError> {
    let rows = rows(lists, "List.interleave")?;
    let widest = rows.iter().map(Vec::len).max().unwrap_or(0);
    Ok(list((0..widest).flat_map(|column| rows.iter().filter_map(move |row| row.get(column).cloned()).collect::<Vec<_>>()).collect()))
}

pub fn intersperse(list_: &Js, between: &Js) -> Result<Js, EvalError> {
    let items = members(list_, "List.intersperse")?;
    let mut out = Vec::with_capacity(items.len() * 2);
    for (at, item) in items.into_iter().enumerate() {
        if at > 0 {
            out.push(between.clone());
        }
        out.push(item);
    }
    Ok(list(out))
}

pub fn window(list_: &Js, size: &Js) -> Result<Js, EvalError> {
    let size = size_of_at_least_one(size, "List.window")?;
    let items = members(list_, "List.window")?;
    Ok(list(items.windows(size).map(|run| list(run.to_vec())).collect()))
}

pub fn window_by2(list_: &Js) -> Result<Js, EvalError> {
    let items = members(list_, "List.windowBy2")?;
    Ok(list(items.windows(2).map(|run| pair(run[0].clone(), run[1].clone())).collect()))
}

pub fn sized_chunk(list_: &Js, size: &Js) -> Result<Js, EvalError> {
    let size = size_of_at_least_one(size, "List.sizedChunk")?;
    let items = members(list_, "List.sizedChunk")?;
    Ok(list(items.chunks(size).map(|piece| list(piece.to_vec())).collect()))
}

pub fn repeat(value: &Js, times: &Js, limits: &Limits) -> Result<Js, EvalError> {
    let times = whole(times, "List.repeat", "times")?.max(0) as u128;
    within_limit("List.repeat", times, limits)?;
    Ok(list(vec![value.clone(); times as usize]))
}

/// How many ways there are to choose `size` of `count`, held at `u128::MAX`
/// once it passes what any limit could be.
fn choices(count: usize, size: usize) -> u128 {
    let size = size.min(count - size.min(count));
    let mut ways: u128 = 1;
    for i in 0..size {
        let next = ways.checked_mul((count - i) as u128).map(|product| product / (i as u128 + 1));
        match next {
            Some(next) => ways = next,
            None => return u128::MAX,
        }
    }
    ways
}

/// Every choice of `size` indexes of `count`, in the order of the list.
fn choose(count: usize, size: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut chosen: Vec<usize> = Vec::with_capacity(size);
    fn step(from: usize, count: usize, size: usize, chosen: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if chosen.len() == size {
            out.push(chosen.clone());
            return;
        }
        for next in from..count {
            chosen.push(next);
            step(next + 1, count, size, chosen, out);
            chosen.pop();
        }
    }
    step(0, count, size, &mut chosen, &mut out);
    out
}

pub fn combinations(list_: &Js, size: &Js, limits: &Limits) -> Result<Js, EvalError> {
    let items = members(list_, "List.combinations")?;
    let size = whole(size, "List.combinations", "size")?;
    if size < 0 || size as usize > items.len() {
        return Ok(list(vec![]));
    }
    within_limit("List.combinations", choices(items.len(), size as usize), limits)?;
    Ok(list(choose(items.len(), size as usize).into_iter().map(|at| list(at.into_iter().map(|i| items[i].clone()).collect())).collect()))
}

pub fn combination_pairs(list_: &Js, limits: &Limits) -> Result<Js, EvalError> {
    let items = members(list_, "List.combinationPairs")?;
    if items.len() < 2 {
        return Ok(list(vec![]));
    }
    within_limit("List.combinationPairs", choices(items.len(), 2), limits)?;
    Ok(list(choose(items.len(), 2).into_iter().map(|at| pair(items[at[0]].clone(), items[at[1]].clone())).collect()))
}

pub fn permutations(list_: &Js, limits: &Limits) -> Result<Js, EvalError> {
    let items = members(list_, "List.permutations")?;
    let mut orders: u128 = 1;
    for next in 2..=items.len() as u128 {
        orders = orders.saturating_mul(next);
    }
    within_limit("List.permutations", orders, limits)?;
    fn arrange(left: &[Js]) -> Vec<Vec<Js>> {
        if left.is_empty() {
            return vec![vec![]];
        }
        let mut out = Vec::new();
        for at in 0..left.len() {
            let mut others = left.to_vec();
            let head = others.remove(at);
            for mut tail in arrange(&others) {
                tail.insert(0, head.clone());
                out.push(tail);
            }
        }
        out
    }
    Ok(list(arrange(&items).into_iter().map(list).collect()))
}

pub fn flat(lists: &Js) -> Result<Js, EvalError> {
    let mut out = Vec::new();
    for each in members(lists, "List.flat")? {
        out.extend(members(&each, "List.flat")?);
    }
    Ok(list(out))
}

pub fn key_find(pairs: &Js, key: &Js) -> Result<Js, EvalError> {
    for each in members(pairs, "List.keyFind")? {
        let (first, second) = parts(&each, "List.keyFind")?;
        if same(&first, key)? {
            return Ok(second);
        }
    }
    Ok(Js::Null)
}

pub fn key_filter(pairs: &Js, key: &Js) -> Result<Js, EvalError> {
    let mut values = Vec::new();
    for each in members(pairs, "List.keyFilter")? {
        let (first, second) = parts(&each, "List.keyFilter")?;
        if same(&first, key)? {
            values.push(second);
        }
    }
    Ok(list(values))
}

pub fn key_pop(pairs: &Js, key: &Js) -> Result<Js, EvalError> {
    let mut items = members(pairs, "List.keyPop")?;
    for at in 0..items.len() {
        let (first, second) = parts(&items[at], "List.keyPop")?;
        if same(&first, key)? {
            items.remove(at);
            return Ok(pair(second, list(items)));
        }
    }
    Ok(Js::Null)
}

pub fn key_set(pairs: &Js, key: &Js, value: &Js) -> Result<Js, EvalError> {
    let mut items = members(pairs, "List.keySet")?;
    for at in 0..items.len() {
        let (first, _) = parts(&items[at], "List.keySet")?;
        if same(&first, key)? {
            items[at] = pair(key.clone(), value.clone());
            return Ok(list(items));
        }
    }
    items.push(pair(key.clone(), value.clone()));
    Ok(list(items))
}

#[cfg(test)]
mod tests {
    use crate::js::Js;
    use crate::limits::Limits;
    use crate::stdlib::{Surroundings, apply_namespaced};
    use serde_json::{Value, json};

    fn js(value: &Value) -> Js {
        match value {
            Value::Null => Js::Null,
            Value::Bool(b) => Js::Bool(*b),
            Value::Number(n) => Js::Number(n.as_f64().unwrap()),
            Value::String(s) => Js::str(s.as_str()),
            Value::Array(items) => Js::array(items.iter().map(js).collect()),
            Value::Object(_) => panic!("a plain list is enough here"),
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

    /// A record the run holds, standing in for a deal a walk read.
    fn record(name: &str) -> Js {
        let instance = crate::bindings::InstanceBinding { name: name.into(), adapter_slug: "crm".into(), credential_name: None, construction_config: Vec::new(), schema: None };
        Js::Record(std::rc::Rc::new(crate::bindings::Binding::Instance(std::rc::Rc::new(instance))))
    }

    /// The members a list of lists holds, in order, one level down at most.
    fn leaves(value: &Js) -> Vec<Js> {
        match value {
            Js::Array(items) => items.items().iter().flat_map(|item| if matches!(item, Js::Array(_)) { leaves(item) } else { vec![item.clone()] }).collect(),
            other => vec![other.clone()],
        }
    }

    #[test]
    fn a_list_of_records_comes_out_as_the_same_records_so_each_can_still_be_linked_and_written() {
        let (a, b, c) = (record("a"), record("b"), record("c"));
        let deals = Js::array(vec![a.clone(), b.clone(), c.clone()]);
        let same = |id: &str, args: Vec<Js>, expected: Vec<&Js>| {
            let answer = apply_namespaced(id, &args, around(Limits::default())).unwrap_or_else(|e| panic!("{id}: {e:?}"));
            let got = leaves(&answer);
            assert_eq!(got.len(), expected.len(), "{id}");
            for (got, expected) in got.iter().zip(expected) {
                assert!(crate::js::strict_equals(got, expected), "{id}: a member came out as another value");
            }
        };
        same("list.take", vec![deals.clone(), Js::Number(2.0)], vec![&a, &b]);
        same("list.drop", vec![deals.clone(), Js::Number(2.0)], vec![&c]);
        same("list.reverse", vec![deals.clone()], vec![&c, &b, &a]);
        same("list.split", vec![deals.clone(), Js::Number(1.0)], vec![&a, &b, &c]);
        same("list.window_by2", vec![deals.clone()], vec![&a, &b, &b, &c]);
        same("list.zip", vec![deals.clone(), deals.clone()], vec![&a, &a, &b, &b, &c, &c]);
        same("list.combination_pairs", vec![deals.clone()], vec![&a, &b, &a, &c, &b, &c]);
        same("list.repeat", vec![a.clone(), Js::Number(2.0)], vec![&a, &a]);
    }

    #[test]
    fn take_drop_and_rest_cut_a_list_at_a_count() {
        assert_eq!(answer("list.take", json!([[1, 2, 3, 4], 2])), json!([1, 2]));
        assert_eq!(answer("list.take", json!([[1, 2, 3], 0])), json!([]));
        assert_eq!(answer("list.take", json!([[1, 2, 3], -1])), json!([]));
        assert_eq!(answer("list.take", json!([[1, 2, 3], 9])), json!([1, 2, 3]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3, 4], 2])), json!([3, 4]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3], 0])), json!([1, 2, 3]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3], -2])), json!([1, 2, 3]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3], 9])), json!([]));
        assert_eq!(answer("list.rest", json!([[1, 2, 3]])), json!([2, 3]));
        assert_eq!(answer("list.rest", json!([[1]])), json!([]));
        assert_eq!(answer("list.rest", json!([[]])), json!(null));
        assert_eq!(answer("list.rest", json!([null])), json!(null));
    }

    #[test]
    fn an_absent_list_is_an_empty_one() {
        assert_eq!(answer("list.take", json!([null, 2])), json!([]));
        assert_eq!(answer("list.reverse", json!([null])), json!([]));
        assert_eq!(answer("list.zip", json!([null, [1]])), json!([]));
        assert_eq!(answer("list.unzip", json!([null])), json!([[], []]));
        assert_eq!(answer("list.flat", json!([null])), json!([]));
        assert_eq!(answer("list.permutations", json!([null])), json!([[]]));
        assert_eq!(answer("list.key_find", json!([null, "a"])), json!(null));
    }

    #[test]
    fn a_fraction_where_a_count_is_asked_fails_the_run_naming_it() {
        for (id, args) in [("list.take", json!([[1, 2], 1.5])), ("list.drop", json!([[1, 2], 0.5])), ("list.split", json!([[1, 2], 1.5])), ("list.window", json!([[1, 2], 1.5]))] {
            let said = failure(id, args, Limits::default());
            assert!(said.contains("whole number") && (said.contains("this is 1.5") || said.contains("this is 0.5")), "{id}: {said}");
        }
    }

    #[test]
    fn reverse_and_split_move_members() {
        assert_eq!(answer("list.reverse", json!([[1, 2, 3]])), json!([3, 2, 1]));
        assert_eq!(answer("list.split", json!([[1, 2, 3, 4], 1])), json!([[1], [2, 3, 4]]));
        assert_eq!(answer("list.split", json!([[1, 2], 0])), json!([[], [1, 2]]));
        assert_eq!(answer("list.split", json!([[1, 2], -1])), json!([[], [1, 2]]));
        assert_eq!(answer("list.split", json!([[1, 2], 5])), json!([[1, 2], []]));
    }

    #[test]
    fn zip_stops_at_the_shorter_list_and_strict_zip_is_absent_for_two_lengths() {
        assert_eq!(answer("list.zip", json!([[1, 2, 3], ["a", "b"]])), json!([[1, "a"], [2, "b"]]));
        assert_eq!(answer("list.zip", json!([[], ["a"]])), json!([]));
        assert_eq!(answer("list.strict_zip", json!([[1, 2], ["a", "b"]])), json!([[1, "a"], [2, "b"]]));
        assert_eq!(answer("list.strict_zip", json!([[1, 2, 3], ["a", "b"]])), json!(null));
        assert_eq!(answer("list.strict_zip", json!([[], []])), json!([]));
    }

    #[test]
    fn unzip_and_transpose_turn_a_list_inside_out() {
        assert_eq!(answer("list.unzip", json!([[[1, "a"], [2, "b"]]])), json!([[1, 2], ["a", "b"]]));
        assert_eq!(answer("list.unzip", json!([[]])), json!([[], []]));
        assert_eq!(answer("list.transpose", json!([[[1, 2, 3], [4, 5, 6]]])), json!([[1, 4], [2, 5], [3, 6]]));
        assert_eq!(answer("list.transpose", json!([[[1, 2, 3], [101, 102], [201, 202, 203]]])), json!([[1, 101, 201], [2, 102, 202], [3, 203]]));
        assert_eq!(answer("list.transpose", json!([[]])), json!([]));
    }

    #[test]
    fn interleave_takes_one_from_each_in_turn_and_intersperse_puts_one_between() {
        assert_eq!(answer("list.interleave", json!([[[1, 2], [101, 102], [201, 202]]])), json!([1, 101, 201, 2, 102, 202]));
        assert_eq!(answer("list.interleave", json!([[[1, 2, 3], [10]]])), json!([1, 10, 2, 3]));
        assert_eq!(answer("list.interleave", json!([[]])), json!([]));
        assert_eq!(answer("list.intersperse", json!([[1, 2, 3], 0])), json!([1, 0, 2, 0, 3]));
        assert_eq!(answer("list.intersperse", json!([[1], 0])), json!([1]));
        assert_eq!(answer("list.intersperse", json!([[], 0])), json!([]));
    }

    #[test]
    fn window_and_sized_chunk_fail_the_run_for_a_size_below_one() {
        assert_eq!(answer("list.window", json!([[1, 2, 3, 4], 2])), json!([[1, 2], [2, 3], [3, 4]]));
        assert_eq!(answer("list.window", json!([[1, 2, 3, 4], 4])), json!([[1, 2, 3, 4]]));
        assert_eq!(answer("list.window", json!([[1, 2], 3])), json!([]));
        assert_eq!(answer("list.window_by2", json!([[1, 2, 3]])), json!([[1, 2], [2, 3]]));
        assert_eq!(answer("list.window_by2", json!([[1]])), json!([]));
        assert_eq!(answer("list.sized_chunk", json!([[1, 2, 3, 4, 5], 2])), json!([[1, 2], [3, 4], [5]]));
        assert_eq!(answer("list.sized_chunk", json!([[], 2])), json!([]));
        for (id, size) in [("list.window", 0), ("list.window", -1), ("list.sized_chunk", 0)] {
            let said = failure(id, json!([[1, 2, 3], size]), Limits::default());
            assert!(said.contains("size") && said.contains("at least 1"), "{id}: {said}");
        }
    }

    #[test]
    fn repeat_builds_a_list_of_one_value() {
        assert_eq!(answer("list.repeat", json!(["a", 3])), json!(["a", "a", "a"]));
        assert_eq!(answer("list.repeat", json!(["a", 0])), json!([]));
        assert_eq!(answer("list.repeat", json!(["a", -2])), json!([]));
        assert_eq!(answer("list.repeat", json!([[1], 2])), json!([[1], [1]]));
    }

    #[test]
    fn combinations_and_permutations_are_in_the_order_gleam_gives() {
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], 2])), json!([[1, 2], [1, 3], [2, 3]]));
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], 0])), json!([[]]));
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], 4])), json!([]));
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], -1])), json!([]));
        assert_eq!(answer("list.combination_pairs", json!([[1, 2, 3]])), json!([[1, 2], [1, 3], [2, 3]]));
        assert_eq!(answer("list.combination_pairs", json!([[1]])), json!([]));
        assert_eq!(answer("list.permutations", json!([[1, 2, 3]])), json!([[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]]));
        assert_eq!(answer("list.permutations", json!([[]])), json!([[]]));
        assert_eq!(answer("list.permutations", json!([[1, 1]])), json!([[1, 1], [1, 1]]));
    }

    #[test]
    fn a_long_answer_fails_by_the_collection_limit_before_it_is_built() {
        let limits = Limits { max_collection_items: 100, ..Limits::default() };
        let twelve: Vec<u32> = (1..=12).collect();
        for (id, args) in [
            ("list.permutations", json!([twelve])),
            ("list.combinations", json!([(1..=30).collect::<Vec<u32>>(), 15])),
            ("list.combination_pairs", json!([(1..=30).collect::<Vec<u32>>()])),
            ("list.repeat", json!(["a", 1_000_000_000])),
        ] {
            let said = failure(id, args, limits);
            assert!(said.starts_with("MOVENG_LIMIT_COLLECTION_SIZE"), "{id}: {said}");
            assert!(said.contains("List."), "{id}: {said}");
        }
        // The size is the answer's own: five members are 120 permutations, past 100; four are 24.
        assert!(failure("list.permutations", json!([[1, 2, 3, 4, 5]]), limits).starts_with("MOVENG_LIMIT_COLLECTION_SIZE"));
        let four = apply_namespaced("list.permutations", &[js(&json!([1, 2, 3, 4]))], around(limits)).unwrap();
        assert_eq!(plain(&four).as_array().map(Vec::len), Some(24));
    }

    #[test]
    fn flat_joins_one_level_and_skips_an_absent_member() {
        assert_eq!(answer("list.flat", json!([[[1, 2], [3], []]])), json!([1, 2, 3]));
        assert_eq!(answer("list.flat", json!([[[1], null, [2]]])), json!([1, 2]));
        assert_eq!(answer("list.flat", json!([[[[1]], [[2]]]])), json!([[1], [2]]));
    }

    #[test]
    fn the_key_functions_read_pairs_by_their_first_member() {
        let pairs = json!([["a", 1], ["b", 2], ["a", 3]]);
        assert_eq!(answer("list.key_find", json!([pairs, "b"])), json!(2));
        assert_eq!(answer("list.key_find", json!([pairs, "a"])), json!(1));
        assert_eq!(answer("list.key_find", json!([pairs, "z"])), json!(null));
        assert_eq!(answer("list.key_filter", json!([pairs, "a"])), json!([1, 3]));
        assert_eq!(answer("list.key_filter", json!([pairs, "z"])), json!([]));
        assert_eq!(answer("list.key_pop", json!([pairs, "a"])), json!([1, [["b", 2], ["a", 3]]]));
        assert_eq!(answer("list.key_pop", json!([pairs, "z"])), json!(null));
        assert_eq!(answer("list.key_set", json!([pairs, "a", 9])), json!([["a", 9], ["b", 2], ["a", 3]]));
        assert_eq!(answer("list.key_set", json!([pairs, "z", 9])), json!([["a", 1], ["b", 2], ["a", 3], ["z", 9]]));
        // `==` compares a number with a number, never with its text.
        assert_eq!(answer("list.key_find", json!([[[1, "x"]], "1"])), json!(null));
    }
}
