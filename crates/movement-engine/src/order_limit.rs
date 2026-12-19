//! What one hop pushes to the adapter for its fetch (`hop_pushdown`, closed
//! over the hop's scope), and the hop's ORDER BY / LIMIT applied to what came
//! back (`apply_hop_order_limit`). This is the one implementation: the
//! TypeScript this was ported from is gone.
//!
//! The engine filters, sorts and slices what comes back whatever it sent,
//! so a WHERE or an ORDER BY the adapter ignores costs only a bigger fetch.
//! A LIMIT is not so: one honoured without the whole WHERE cannot be
//! repaired, as the records past it never came back, so it is sent only
//! where the source applies the whole WHERE.
//! What the adapter is ASKED is part of the contract all the same, so its keys
//! and their order stay as a module already receives them
//! (tests/order_limit_pin.rs holds them to a frozen fixture).

use std::cmp::Ordering;

use movement_parser::lowering::expression::{Cardinality, EdgeStep, Expression, ListElement, OrderDirection, SortCompare};

use crate::env;
use crate::js::{Js, JsObject};

/// `compareOrderValues`: numbers numerically, everything else as text;
/// empty (null, undefined) last whatever the direction. As the comparator a
/// JavaScript sort is handed, so `a - b` may be NaN.
pub fn compare_order_values(a: &Js, b: &Js) -> f64 {
    match (a.is_nullish(), b.is_nullish()) {
        (true, true) => return 0.0,
        (true, false) => return 1.0,
        (false, true) => return -1.0,
        _ => {}
    }
    if let (Js::Number(a), Js::Number(b)) = (a, b) {
        return a - b;
    }
    match a.to_js_string().cmp(&b.to_js_string()) {
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
        std::cmp::Ordering::Greater => 1.0,
    }
}

/// `orderKeyProperty`: the bare property of the landed record an ordering
/// key names, the one key shape an adapter can be asked to sort by.
pub fn order_key_property(key: Option<&Expression>) -> Option<&str> {
    match key {
        Some(Expression::Property { property_type_id, .. }) => Some(property_type_id),
        _ => None,
    }
}

fn direction_text(direction: Option<OrderDirection>) -> &'static str {
    match direction {
        Some(OrderDirection::Desc) => "desc",
        Some(OrderDirection::Asc) | None => "asc",
    }
}

/// `hop_pushdown`: the WHERE when it is pure, the ORDER BY when its key is a
/// bare property, and the LIMIT when the sort it came with is pushed too (a
/// truncated fetch the engine then sorts would answer the wrong records)
/// and the WHERE is absent or sent whole (a module's first N records, the
/// engine's WHERE then applied to those N alone, would miss every match
/// past them); a WHERE sent whole to a source that applies only part of it
/// withholds the LIMIT too (traverse.rs `pushdown_args`, by the catalog).
/// Order loses no record, so it goes either way. The engine
/// sorts and limits what it kept after its own WHERE whatever was sent
/// (`apply_hop_order_limit`).
pub struct Pushdown<'s> {
    pub where_: Option<&'s Expression>,
    pub order_by: Option<(&'s str, &'static str)>,
    pub limit: Option<f64>,
}

pub fn hop_pushdown(step: &EdgeStep) -> Pushdown<'_> {
    let read_bare = |list: &Expression| matches!(list, Expression::Property { .. } | Expression::EdgeProperty { .. });
    let where_ = step
        .expression_filter
        .as_deref()
        .filter(|filter| crate::filter::pure_leaf_reads(filter).is_some() && membership_on_fields(filter, &read_bare));
    let cardinality = step.cardinality.as_ref();
    let key = cardinality.and_then(|c| c.order_by.as_deref());
    let property = order_key_property(key);
    let pushes_order = key.is_none() || property.is_some();
    let mut pushdown = Pushdown {
        where_,
        order_by: property.map(|p| (p, direction_text(cardinality.and_then(|c| c.order_direction)))),
        limit: cardinality.and_then(|c| c.limit).filter(|_| pushes_order).map(|n| n.0),
    };
    if step.expression_filter.is_some() && where_.is_none() {
        pushdown.withhold_where();
    }
    pushdown
}

/// Whether a module can read every list membership in `where_`: each
/// `contains` tests a field of the landed record, its left side a read
/// `field` accepts. A list read on through a field (`d.Meta.Labels`), off an
/// earlier hop's record, or one the program holds or writes is the engine's
/// to test, as an impure WHERE is: the WHERE is not sent. The checker's
/// gate holds the same rule (families/walks.rs `membership_on_fields`).
pub fn membership_on_fields(where_: &Expression, field: &dyn Fn(&Expression) -> bool) -> bool {
    let each = |e: &Expression| membership_on_fields(e, field);
    match where_ {
        Expression::Compare { op: movement_parser::lowering::expression::FilterOperator::Contains, left, right } => field(left) && each(right),
        Expression::Compare { left, right, .. } | Expression::Arithmetic { left, right, .. } => each(left) && each(right),
        Expression::Logical { operands, .. } => operands.iter().all(each),
        Expression::Not { expression } | Expression::Negate { expression } => each(expression),
        Expression::Conditional { condition, then, else_ } => each(condition) && each(then) && each(else_),
        Expression::At { expression, index } => each(expression) && each(index),
        Expression::Concat { parts } => parts.iter().all(each),
        Expression::List { elements } => elements.iter().all(|e| match e {
            ListElement::Expression(e) => each(e),
            ListElement::Spread(spread) => each(&spread.expression),
        }),
        _ => true,
    }
}

/// A leaf of the pushed WHERE swapped for the scalar, or list of scalars,
/// the hop's scope already holds (traverse.rs `closed_over`): by node, as
/// `replacePureLeaves` keys by identity.
pub struct Substitution<'e> {
    pub leaf: &'e Expression,
    pub value: Js,
}

impl Pushdown<'_> {
    /// The WHERE kept by the engine, and the LIMIT with it.
    pub fn withhold_where(&mut self) {
        self.where_ = None;
        self.limit = None;
    }

    /// The WHERE sent, but to a source that applies only part of it: the
    /// LIMIT is the engine's, applied after the whole WHERE.
    pub fn withhold_limit(&mut self) {
        self.limit = None;
    }

    /// The pushdown's members as the getRelated input spreads them, in
    /// `hop_pushdown`'s key order: `where`, `orderBy`, `limit`.
    pub fn members(&self, substitutions: &[Substitution<'_>]) -> Vec<(String, Js)> {
        let mut members = Vec::new();
        if let Some(where_) = self.where_ {
            members.push(("where".to_string(), replace_pure_leaves(where_, substitutions)));
        }
        if let Some((field, direction)) = self.order_by {
            members.push(("orderBy".to_string(), env::object_of(vec![("fieldId", Js::str(field)), ("direction", Js::str(direction))])));
        }
        if let Some(limit) = self.limit {
            members.push(("limit".to_string(), Js::Number(limit)));
        }
        members
    }
}

/// `replacePureLeaves`: the predicate as the JavaScript object the
/// lowering wrote, with the substituted leaves swapped for `{type: 'static',
/// value}`. A node it descends is copied as `{...expr, child: …}` copies it,
/// every key in its place; any other is written as it is.
pub fn replace_pure_leaves(expr: &Expression, substitutions: &[Substitution<'_>]) -> Js {
    let static_ = |value: Js| env::object_of(vec![("type", Js::str("static")), ("value", value)]);
    if let Some(found) = substitutions.iter().find(|s| std::ptr::eq(s.leaf, expr)) {
        return match &found.value {
            // A list is written out, each member its own `static`.
            Js::Array(members) => env::object_of(vec![("type", Js::str("list")), ("elements", Js::array(members.items().iter().cloned().map(static_).collect()))]),
            value => static_(value.clone()),
        };
    }
    let whole = || env::js_of_serialized(expr);
    let rebuilt = |children: Vec<(&str, Js)>| {
        let Js::Object(object) = whole() else { unreachable!("an expression is an object") };
        let mut object = JsObject::clone_of(&object);
        for (key, child) in children {
            object.set(key.to_string(), child);
        }
        Js::object(object)
    };
    let each = |items: &[Expression]| Js::array(items.iter().map(|e| replace_pure_leaves(e, substitutions)).collect());
    match expr {
        Expression::List { elements } => {
            let items = elements
                .iter()
                .map(|element| match element {
                    ListElement::Expression(e) => replace_pure_leaves(e, substitutions),
                    ListElement::Spread(spread) => {
                        let Js::Object(object) = env::js_of_serialized(element) else {
                            unreachable!("a spread is an object")
                        };
                        let mut object = JsObject::clone_of(&object);
                        object.set("expression".into(), replace_pure_leaves(&spread.expression, substitutions));
                        Js::object(object)
                    }
                })
                .collect();
            rebuilt(vec![("elements", Js::array(items))])
        }
        Expression::Compare { left, right, .. } | Expression::Arithmetic { left, right, .. } => {
            rebuilt(vec![("left", replace_pure_leaves(left, substitutions)), ("right", replace_pure_leaves(right, substitutions))])
        }
        Expression::Logical { operands, .. } => rebuilt(vec![("operands", each(operands))]),
        Expression::Not { expression } | Expression::Negate { expression } => {
            rebuilt(vec![("expression", replace_pure_leaves(expression, substitutions))])
        }
        Expression::Concat { parts } => rebuilt(vec![("parts", each(parts))]),
        Expression::Conditional { condition, then, else_ } => rebuilt(vec![
            ("condition", replace_pure_leaves(condition, substitutions)),
            ("then", replace_pure_leaves(then, substitutions)),
            ("else", replace_pure_leaves(else_, substitutions)),
        ]),
        Expression::At { expression, index } => rebuilt(vec![
            ("expression", replace_pure_leaves(expression, substitutions)),
            ("index", replace_pure_leaves(index, substitutions)),
        ]),
        _ => whole(),
    }
}

/// `asPushableScalar`: what a value can stand in as a `static` operand. Null
/// and absent are not: `x == NULL` is a presence question the engine answers.
pub fn pushable_scalar(value: &Js) -> Option<Js> {
    matches!(value, Js::String(_) | Js::Number(_) | Js::Bool(_)).then(|| value.clone())
}

/// What a value the hop's scope holds can be sent as: a scalar
/// (`pushable_scalar`), or a list every member of which is one, written out
/// as a list. A list holding an absent member or a record is not.
pub fn pushable_value(value: &Js) -> Option<Js> {
    match value {
        Js::Array(members) => members.items().iter().all(|member| pushable_scalar(member).is_some()).then(|| value.clone()),
        value => pushable_scalar(value),
    }
}

/// `apply_hop_order_limit` over `count` items whose ORDER BY keys `keys` holds
/// (read only when the hop orders): the items' indices, sorted and sliced.
pub fn apply_hop_order_limit(count: usize, cardinality: Option<&Cardinality>, keys: Option<&[Js]>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let Some(cardinality) = cardinality else { return order };
    if cardinality.order_by.is_some() {
        let keys = keys.expect("an ordered hop's keys are read before it is sorted");
        order = sort_by_order_key(keys, cardinality.order_direction);
    }
    if let Some(limit) = cardinality.limit {
        order.truncate(slice_end(limit.0, order.len()));
    }
    order
}

/// The indices of the first records a hop's LIMIT keeps, in the order they
/// arrived: for a hop whose records are already in the walk's order.
pub fn apply_hop_limit(count: usize, cardinality: Option<&Cardinality>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    if let Some(limit) = cardinality.and_then(|c| c.limit) {
        order.truncate(slice_end(limit.0, order.len()));
    }
    order
}

/// `slice(0, limit)`'s end: the limit truncated toward zero, counted from
/// the end when negative, clamped to the list.
fn slice_end(limit: f64, len: usize) -> usize {
    if limit.is_nan() {
        return 0;
    }
    let end = limit.trunc();
    let len_f = len as f64;
    let end = if end < 0.0 { (len_f + end).max(0.0) } else { end.min(len_f) };
    end as usize
}

/// `sortByOrderKey`: a stable sort of the items by their keys, empty keys
/// last whatever the direction, ties in arrival order. The order of the
/// indices into `keys`.
///
/// Sorted as V8's `Array.prototype.sort` sorts, step for step (its TimSort,
/// below; a comparator's NaN read as 0), so that keys whose text and numeric
/// orders disagree — numbers mixed with texts, a comparator no total order
/// agrees with — land where JavaScript puts them at every length, not only
/// where any stable sort would agree.
pub fn sort_by_order_key(keys: &[Js], direction: Option<OrderDirection>) -> Vec<usize> {
    let sign = if matches!(direction, Some(OrderDirection::Desc)) { -1.0 } else { 1.0 };
    let compare = |a: usize, b: usize| -> f64 {
        let by_key = compare_order_values(&keys[a], &keys[b]);
        let result = if by_key != 0.0 {
            if keys[a].is_nullish() || keys[b].is_nullish() { by_key } else { by_key * sign }
        } else {
            a as f64 - b as f64
        };
        if result.is_nan() { 0.0 } else { result }
    };
    let mut items: Vec<usize> = (0..keys.len()).collect();
    v8_sort(&mut items, &compare);
    items
}

/// What a typed sort ranks a member (or what its function answered for
/// one) by; `None` where there is nothing to rank, which goes last as an
/// absent member does.
#[derive(PartialEq, PartialOrd)]
enum Rank {
    At(f64),
    Text(String),
}

fn rank(kind: SortCompare, value: &Js) -> Option<Rank> {
    if value.is_nullish() {
        return None;
    }
    match kind {
        // As the number folds read a member (`+`'s reading); one that reads
        // as no number is ranked as an absent one.
        SortCompare::Number => Some(value.to_number()).filter(|n| !n.is_nan()).map(Rank::At),
        SortCompare::Text => Some(Rank::Text(value.to_js_string())),
        SortCompare::Date | SortCompare::Datetime => member_instant(value).map(Rank::At),
    }
}

/// The instant a date member names, as `Date.earliest` and `Date.sort` both
/// read one: as `<` reads a date (`filter::to_epoch_ms`: a date is midnight
/// UTC, a number that many milliseconds after the epoch), and `None` for an
/// absent member, text that reads as no date, or a boolean (which the epoch
/// reading would take for 0 or 1).
pub(crate) fn member_instant(member: &Js) -> Option<f64> {
    if matches!(member, Js::Bool(_)) {
        return None;
    }
    crate::filter::to_epoch_ms(member)
}

/// How a typed sort (`Number.sort`, `Text.sort`, `Date.sort`,
/// `DateTime.sort`) orders two members, ascending: by `kind`, and one with
/// nothing to rank (absent, a number that reads as none, text that reads as
/// no date) after every one that has, as `compare_order_values` puts an
/// absent one.
pub fn compare_as(kind: SortCompare, a: &Js, b: &Js) -> Ordering {
    match (rank(kind, a), rank(kind, b)) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

/// `sort_by_order_key` by a typed sort's comparison: stable, what has
/// nothing to rank last whatever the direction, which reverses only the
/// members that rank. The order of the indices into `keys`.
pub fn sort_by_order_key_as(kind: SortCompare, keys: &[Js], direction: Option<OrderDirection>) -> Vec<usize> {
    let descending = matches!(direction, Some(OrderDirection::Desc));
    let compare = |a: usize, b: usize| -> f64 {
        let ranked = |i: usize| rank(kind, &keys[i]).is_some();
        let by_key = match compare_as(kind, &keys[a], &keys[b]) {
            Ordering::Less => -1.0,
            Ordering::Equal => return a as f64 - b as f64,
            Ordering::Greater => 1.0,
        };
        if descending && ranked(a) && ranked(b) { -by_key } else { by_key }
    };
    let mut items: Vec<usize> = (0..keys.len()).collect();
    v8_sort(&mut items, &compare);
    items
}

/// V8's ArrayTimSort (v8/third_party/v8/builtins/array-sort.tq, Node 22's
/// V8 12.4), ported step for step so that a comparator no total order agrees
/// with (keys mixing numbers with text) lands every item where JavaScript
/// lands it: the minimum run length, the runs found and reversed, binary
/// insertion, the pending-run stack and its invariants, the galloping
/// merges with their shared `minGallop`, and the early exits V8 takes when
/// an inconsistent comparator empties a run.
fn v8_sort(items: &mut [usize], compare: &dyn Fn(usize, usize) -> f64) {
    let length = items.len();
    if length < 2 {
        return;
    }
    let mut sort = TimSort { work: items, compare, runs: Vec::new(), min_gallop: MIN_GALLOP };
    let mut remaining = length;
    let mut low = 0;
    let min_run = min_run_length(remaining);
    while remaining != 0 {
        let mut run = sort.count_and_make_run(low, low + remaining);
        if run < min_run {
            let forced = min_run.min(remaining);
            sort.binary_insertion_sort(low, low + run, low + forced);
            run = forced;
        }
        sort.runs.push((low, run));
        sort.merge_collapse();
        low += run;
        remaining -= run;
    }
    sort.merge_force_collapse();
}

/// `kMinGallopWins`, and `minGallop`'s first value.
const MIN_GALLOP: usize = 7;

/// `ComputeMinRunLength`.
fn min_run_length(n: usize) -> usize {
    let (mut n, mut r) = (n, 0);
    while n >= 64 {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

struct TimSort<'a> {
    work: &'a mut [usize],
    compare: &'a dyn Fn(usize, usize) -> f64,
    /// The pending runs: `(base, length)`.
    runs: Vec<(usize, usize)>,
    min_gallop: usize,
}

/// Which array a gallop reads: the work array, or the merge's copy of a run.
#[derive(Clone, Copy)]
enum Side {
    Work,
    Temp,
}

impl TimSort<'_> {
    fn order(&self, a: usize, b: usize) -> f64 {
        (self.compare)(a, b)
    }

    fn count_and_make_run(&mut self, low_arg: usize, high: usize) -> usize {
        let low = low_arg + 1;
        if low == high {
            return 1;
        }
        let mut run = 2;
        let descending = self.order(self.work[low], self.work[low - 1]) < 0.0;
        let mut previous = self.work[low];
        for index in low + 1..high {
            let current = self.work[index];
            let order = self.order(current, previous);
            if descending { if order >= 0.0 { break } } else if order < 0.0 { break }
            previous = current;
            run += 1;
        }
        if descending {
            self.work[low_arg..low_arg + run].reverse();
        }
        run
    }

    fn binary_insertion_sort(&mut self, low: usize, start: usize, high: usize) {
        let mut start = if low == start { start + 1 } else { start };
        while start < high {
            let (mut left, mut right) = (low, start);
            let pivot = self.work[start];
            while left < right {
                let mid = left + ((right - left) >> 1);
                if self.order(pivot, self.work[mid]) < 0.0 { right = mid } else { left = mid + 1 }
            }
            self.work.copy_within(left..start, left + 1);
            self.work[left] = pivot;
            start += 1;
        }
    }

    /// `RunInvariantEstablished`.
    fn invariant(&self, n: usize) -> bool {
        if n < 2 {
            return true;
        }
        self.runs[n - 2].1 > self.runs[n - 1].1 + self.runs[n].1
    }

    /// `MergeCollapse`.
    fn merge_collapse(&mut self) {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if !self.invariant(n + 1) || !self.invariant(n) {
                if self.runs[n - 1].1 < self.runs[n + 1].1 {
                    n -= 1;
                }
                self.merge_at(n);
            } else if self.runs[n].1 <= self.runs[n + 1].1 {
                self.merge_at(n);
            } else {
                break;
            }
        }
    }

    /// `MergeForceCollapse`.
    fn merge_force_collapse(&mut self) {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if n > 0 && self.runs[n - 1].1 < self.runs[n + 1].1 {
                n -= 1;
            }
            self.merge_at(n);
        }
    }

    /// `MergeAt`: runs `i` and `i + 1` merged into one.
    fn merge_at(&mut self, i: usize) {
        let (mut base_a, mut length_a) = self.runs[i];
        let (base_b, mut length_b) = self.runs[i + 1];
        self.runs[i].1 = length_a + length_b;
        self.runs.remove(i + 1);
        let key_right = self.work[base_b];
        let k = self.gallop_right(Side::Work, &[], key_right, base_a, length_a, 0);
        base_a += k;
        length_a -= k;
        if length_a == 0 {
            return;
        }
        let key_left = self.work[base_a + length_a - 1];
        length_b = self.gallop_left(Side::Work, &[], key_left, base_b, length_b, length_b - 1);
        if length_b == 0 {
            return;
        }
        if length_a <= length_b {
            self.merge_low(base_a, length_a, base_b, length_b);
        } else {
            self.merge_high(base_a, length_a, base_b, length_b);
        }
    }

    fn at(&self, side: Side, temp: &[usize], index: usize) -> usize {
        match side {
            Side::Work => self.work[index],
            Side::Temp => temp[index],
        }
    }

    /// `GallopLeft`: where `key` goes in the sorted `length` items from
    /// `base`, before any equal to it, starting the search at `hint`.
    fn gallop_left(&self, side: Side, temp: &[usize], key: usize, base: usize, length: usize, hint: usize) -> usize {
        let (mut last_ofs, mut offset) = (0usize, 1usize);
        if self.order(self.at(side, temp, base + hint), key) < 0.0 {
            let max_ofs = length - hint;
            while offset < max_ofs {
                if self.order(self.at(side, temp, base + hint + offset), key) >= 0.0 {
                    break;
                }
                last_ofs = offset;
                offset = (offset << 1) + 1;
            }
            offset = offset.min(max_ofs);
            last_ofs += hint;
            offset += hint;
        } else {
            let max_ofs = hint + 1;
            while offset < max_ofs {
                if self.order(self.at(side, temp, base + hint - offset), key) < 0.0 {
                    break;
                }
                last_ofs = offset;
                offset = (offset << 1) + 1;
            }
            offset = offset.min(max_ofs);
            let tmp = last_ofs;
            // `lastOfs = hint - offset` may be -1 here; it is incremented
            // before use.
            last_ofs = (hint + 1).wrapping_sub(offset).wrapping_sub(1);
            offset = hint - tmp;
        }
        last_ofs = last_ofs.wrapping_add(1);
        while last_ofs < offset {
            let m = last_ofs + ((offset - last_ofs) >> 1);
            if self.order(self.at(side, temp, base + m), key) < 0.0 { last_ofs = m + 1 } else { offset = m }
        }
        offset
    }

    /// `GallopRight`: where `key` goes in the sorted `length` items from
    /// `base`, after any equal to it, starting the search at `hint`.
    fn gallop_right(&self, side: Side, temp: &[usize], key: usize, base: usize, length: usize, hint: usize) -> usize {
        let (mut last_ofs, mut offset) = (0usize, 1usize);
        if self.order(key, self.at(side, temp, base + hint)) < 0.0 {
            let max_ofs = hint + 1;
            while offset < max_ofs {
                if self.order(key, self.at(side, temp, base + hint - offset)) >= 0.0 {
                    break;
                }
                last_ofs = offset;
                offset = (offset << 1) + 1;
            }
            offset = offset.min(max_ofs);
            let tmp = last_ofs;
            last_ofs = (hint + 1).wrapping_sub(offset).wrapping_sub(1);
            offset = hint - tmp;
        } else {
            let max_ofs = length - hint;
            while offset < max_ofs {
                if self.order(key, self.at(side, temp, base + hint + offset)) < 0.0 {
                    break;
                }
                last_ofs = offset;
                offset = (offset << 1) + 1;
            }
            offset = offset.min(max_ofs);
            last_ofs += hint;
            offset += hint;
        }
        last_ofs = last_ofs.wrapping_add(1);
        while last_ofs < offset {
            let m = last_ofs + ((offset - last_ofs) >> 1);
            if self.order(key, self.at(side, temp, base + m)) < 0.0 { offset = m } else { last_ofs = m + 1 }
        }
        offset
    }

    /// `MergeLow`: run A (the shorter) copied out, merged left to right.
    fn merge_low(&mut self, base_a: usize, length_a: usize, base_b: usize, length_b: usize) {
        let (mut length_a, mut length_b) = (length_a, length_b);
        let temp: Vec<usize> = self.work[base_a..base_a + length_a].to_vec();
        let (mut dest, mut cursor_temp, mut cursor_b) = (base_a, 0usize, base_b);
        self.work[dest] = self.work[cursor_b];
        dest += 1;
        cursor_b += 1;
        enum End {
            Succeed,
            CopyB,
        }
        let end = 'merge: {
            length_b -= 1;
            if length_b == 0 {
                break 'merge End::Succeed;
            }
            if length_a == 1 {
                break 'merge End::CopyB;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0usize, 0usize);
                loop {
                    if self.order(self.work[cursor_b], temp[cursor_temp]) < 0.0 {
                        self.work[dest] = self.work[cursor_b];
                        dest += 1;
                        cursor_b += 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 0 {
                            break 'merge End::Succeed;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    } else {
                        self.work[dest] = temp[cursor_temp];
                        dest += 1;
                        cursor_temp += 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 1 {
                            break 'merge End::CopyB;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    wins_a = self.gallop_right(Side::Temp, &temp, self.work[cursor_b], cursor_temp, length_a, 0);
                    if wins_a > 0 {
                        self.work[dest..dest + wins_a].copy_from_slice(&temp[cursor_temp..cursor_temp + wins_a]);
                        dest += wins_a;
                        cursor_temp += wins_a;
                        length_a -= wins_a;
                        if length_a == 1 {
                            break 'merge End::CopyB;
                        }
                        // An inconsistent comparator can empty A here.
                        if length_a == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.work[dest] = self.work[cursor_b];
                    dest += 1;
                    cursor_b += 1;
                    length_b -= 1;
                    if length_b == 0 {
                        break 'merge End::Succeed;
                    }
                    wins_b = self.gallop_left(Side::Work, &[], temp[cursor_temp], cursor_b, length_b, 0);
                    if wins_b > 0 {
                        self.work.copy_within(cursor_b..cursor_b + wins_b, dest);
                        dest += wins_b;
                        cursor_b += wins_b;
                        length_b -= wins_b;
                        if length_b == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.work[dest] = temp[cursor_temp];
                    dest += 1;
                    cursor_temp += 1;
                    length_a -= 1;
                    if length_a == 1 {
                        break 'merge End::CopyB;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        match end {
            End::Succeed => {
                if length_a > 0 {
                    self.work[dest..dest + length_a].copy_from_slice(&temp[cursor_temp..cursor_temp + length_a]);
                }
            }
            End::CopyB => {
                self.work.copy_within(cursor_b..cursor_b + length_b, dest);
                self.work[dest + length_b] = temp[cursor_temp];
            }
        }
    }

    /// `MergeHigh`: run B (the shorter) copied out, merged right to left.
    fn merge_high(&mut self, base_a: usize, length_a: usize, base_b: usize, length_b: usize) {
        let (mut length_a, mut length_b) = (length_a, length_b);
        let temp: Vec<usize> = self.work[base_b..base_b + length_b].to_vec();
        // Cursors run down past the run's start: kept one above, as `isize`
        // would, so `cursor - 1` is V8's index.
        let mut dest = (base_b + length_b - 1) as isize;
        let mut cursor_temp = length_b as isize - 1;
        let mut cursor_a = (base_a + length_a - 1) as isize;
        self.work[dest as usize] = self.work[cursor_a as usize];
        dest -= 1;
        cursor_a -= 1;
        enum End {
            Succeed,
            CopyA,
        }
        let end = 'merge: {
            length_a -= 1;
            if length_a == 0 {
                break 'merge End::Succeed;
            }
            if length_b == 1 {
                break 'merge End::CopyA;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0usize, 0usize);
                loop {
                    if self.order(temp[cursor_temp as usize], self.work[cursor_a as usize]) < 0.0 {
                        self.work[dest as usize] = self.work[cursor_a as usize];
                        dest -= 1;
                        cursor_a -= 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 0 {
                            break 'merge End::Succeed;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    } else {
                        self.work[dest as usize] = temp[cursor_temp as usize];
                        dest -= 1;
                        cursor_temp -= 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 1 {
                            break 'merge End::CopyA;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let k = self.gallop_right(Side::Work, &[], temp[cursor_temp as usize], base_a, length_a, length_a - 1);
                    wins_a = length_a - k;
                    if wins_a > 0 {
                        dest -= wins_a as isize;
                        cursor_a -= wins_a as isize;
                        let from = (cursor_a + 1) as usize;
                        self.work.copy_within(from..from + wins_a, (dest + 1) as usize);
                        length_a -= wins_a;
                        if length_a == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.work[dest as usize] = temp[cursor_temp as usize];
                    dest -= 1;
                    cursor_temp -= 1;
                    length_b -= 1;
                    if length_b == 1 {
                        break 'merge End::CopyA;
                    }
                    let k = self.gallop_left(Side::Temp, &temp, self.work[cursor_a as usize], 0, length_b, length_b - 1);
                    wins_b = length_b - k;
                    if wins_b > 0 {
                        dest -= wins_b as isize;
                        cursor_temp -= wins_b as isize;
                        let from = (cursor_temp + 1) as usize;
                        let to = (dest + 1) as usize;
                        self.work[to..to + wins_b].copy_from_slice(&temp[from..from + wins_b]);
                        length_b -= wins_b;
                        if length_b == 1 {
                            break 'merge End::CopyA;
                        }
                        // An inconsistent comparator can empty B here.
                        if length_b == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.work[dest as usize] = self.work[cursor_a as usize];
                    dest -= 1;
                    cursor_a -= 1;
                    length_a -= 1;
                    if length_a == 0 {
                        break 'merge End::Succeed;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        match end {
            End::Succeed => {
                if length_b > 0 {
                    let to = (dest - (length_b as isize - 1)) as usize;
                    self.work[to..to + length_b].copy_from_slice(&temp[..length_b]);
                }
            }
            End::CopyA => {
                dest -= length_a as isize;
                cursor_a -= length_a as isize;
                let from = (cursor_a + 1) as usize;
                self.work.copy_within(from..from + length_a, (dest + 1) as usize);
                self.work[dest as usize] = temp[cursor_temp as usize];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_keys_sort_last_whatever_the_direction_and_ties_keep_their_order() {
        let keys = [Js::Number(10.0), Js::Null, Js::Number(30.0), Js::Number(10.0), Js::Undefined, Js::Number(20.0)];
        assert_eq!(sort_by_order_key(&keys, None), [0, 3, 5, 2, 1, 4]);
        assert_eq!(sort_by_order_key(&keys, Some(OrderDirection::Desc)), [2, 5, 0, 3, 1, 4]);
    }

    #[test]
    fn mixed_keys_past_64_records_sort_as_v8_sorts_them() {
        // Node: `sortByOrderKey` over these keys (numbers at even places,
        // their texts at odd), 65 of them.
        let mixed: Vec<Js> = (0..65).map(|i| if i % 2 == 0 { Js::Number(f64::from(i)) } else { Js::str(format!("{i}")) }).collect();
        assert_eq!(sort_by_order_key(&mixed, None)[..12], [0, 1, 2, 3, 4, 10, 11, 13, 16, 18, 20, 22]);
        let numbers: Vec<Js> = (0..100).map(|i| Js::Number(f64::from(100 - i))).chain([Js::Null]).collect();
        assert_eq!(sort_by_order_key(&numbers, None)[0], 99, "one kind and empties: a total order");
    }

    #[test]
    fn typed_comparisons_rank_by_their_type_and_put_what_has_no_rank_last() {
        let s = |t: &str| Js::str(t);
        // Number: as numbers, text read as `+` reads it, what reads as no number last.
        let numbers = [Js::Number(10.0), s("9"), Js::Null, s("x"), Js::Number(-1.0), Js::Undefined, Js::Bool(true)];
        assert_eq!(sort_by_order_key_as(SortCompare::Number, &numbers, None), [4, 6, 1, 0, 2, 3, 5]);
        assert_eq!(sort_by_order_key_as(SortCompare::Number, &numbers, Some(OrderDirection::Desc)), [0, 1, 6, 4, 2, 3, 5]);
        // Text: character by character, a number as its text.
        let texts = [s("10"), s("9"), Js::Number(100.0), Js::Null, s("")];
        assert_eq!(sort_by_order_key_as(SortCompare::Text, &texts, None), [4, 0, 2, 1, 3]);
        assert_eq!(sort_by_order_key_as(SortCompare::Text, &texts, Some(OrderDirection::Desc)), [1, 2, 0, 4, 3]);
        // Date and date and time: as instants; no date, a boolean or absent last.
        let dates = [s("2026-03-13"), s("bad"), s("2026-03-12T23:30:00-05:00"), Js::Bool(false), Js::Null, Js::Number(1.0)];
        for kind in [SortCompare::Date, SortCompare::Datetime] {
            assert_eq!(sort_by_order_key_as(kind, &dates, None), [5, 0, 2, 1, 3, 4]);
            assert_eq!(sort_by_order_key_as(kind, &dates, Some(OrderDirection::Desc)), [2, 0, 5, 1, 3, 4]);
        }
        // Ties keep their order, in either direction.
        let ties = [s("2026-03-01T00:00:00Z"), s("2026-03-01T01:00:00+01:00")];
        assert_eq!(sort_by_order_key_as(SortCompare::Datetime, &ties, None), [0, 1]);
        assert_eq!(sort_by_order_key_as(SortCompare::Datetime, &ties, Some(OrderDirection::Desc)), [0, 1]);
        assert_eq!(compare_as(SortCompare::Number, &Js::Number(0.0), &Js::Number(-0.0)), Ordering::Equal);
    }

    #[test]
    fn a_limit_slices_as_javascript_slices() {
        assert_eq!(slice_end(2.0, 5), 2);
        assert_eq!(slice_end(2.9, 5), 2);
        assert_eq!(slice_end(9.0, 5), 5);
        assert_eq!(slice_end(-1.0, 5), 4);
        assert_eq!(slice_end(-9.0, 5), 0);
        assert_eq!(slice_end(f64::NAN, 5), 0);
    }

    /// A scope value is sent as a scalar or a list of scalars; a record, a
    /// list holding one, or a list holding an absent member is not.
    #[test]
    fn a_scope_value_is_sent_as_a_scalar_or_a_list_of_scalars() {
        let texts = Js::array(vec![Js::str("a"), Js::str("b")]);
        assert!(pushable_value(&texts).is_some());
        assert!(pushable_value(&Js::array(Vec::new())).is_some());
        assert_eq!(pushable_value(&Js::Number(1.0)).map(|v| v.to_number()), Some(1.0));
        let record = env::object_of(vec![("Id", Js::str("a"))]);
        for held in [record.clone(), Js::array(vec![record]), Js::array(vec![Js::str("a"), Js::Null]), Js::Null, Js::Undefined] {
            assert!(pushable_value(&held).is_none(), "{held:?}");
        }
    }
}
