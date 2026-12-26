//! The shared predicate unit (packages/movement-lang/expression/filter.ts):
//! `compareValues`, `compareToNull` and `evaluatePredicate`, the scalar
//! comparison semantics the engine and adapters decide filters by.

use std::future::Future;
use std::pin::Pin;

use movement_parser::lowering::expression::{AggregationFunction, ArithmeticOp, Expression, FilterOperator, ListElement, LogicalOp, ObjectMember};

use crate::eval::{EvalError, static_value};
use crate::executor::ready;
use crate::js::{self, Js};
use crate::js_date;

/// `x == null` / `x != null`: the one loose comparison — absent and null
/// both answer it. Any other operator against null is false.
pub fn compare_to_null(op: FilterOperator, value: &Js) -> bool {
    match op {
        FilterOperator::Eq => value.is_nullish(),
        FilterOperator::Neq => !value.is_nullish(),
        _ => false,
    }
}

/// `compareValues`, a date text read as UTC when it names no offset.
/// `within` measures from the host's clock, which
/// this unit does not have: it is handed back, and answered by `within`
/// once the caller has asked the clock.
pub fn compare_values(left: &Js, op: FilterOperator, right: &Js) -> Result<bool, EvalError> {
    Ok(match op {
        FilterOperator::Eq => match (left, right) {
            (Js::Array(a), Js::Array(b)) => set_equals(&a.items(), &b.items()),
            _ => js::strict_equals(left, right),
        },
        FilterOperator::Neq => match (left, right) {
            (Js::Array(a), Js::Array(b)) => !set_equals(&a.items(), &b.items()),
            _ => !js::strict_equals(left, right),
        },
        FilterOperator::Gt => relational_order(left, right).is_some_and(|c| c > 0.0),
        FilterOperator::Gte => relational_order(left, right).is_some_and(|c| c >= 0.0),
        FilterOperator::Lt => relational_order(left, right).is_some_and(|c| c < 0.0),
        FilterOperator::Lte => relational_order(left, right).is_some_and(|c| c <= 0.0),
        FilterOperator::Exists => !left.is_nullish(),
        FilterOperator::In => match right {
            Js::Array(list) => list.items().iter().any(|item| js::same_value_zero(item, left)),
            _ => false,
        },
        FilterOperator::Contains => match (left, right) {
            (Js::String(l), Js::String(r)) => l.as_str().contains(r.as_str()),
            (Js::Array(list), _) => list.items().iter().any(|item| js::same_value_zero(item, right)),
            _ => false,
        },
        FilterOperator::Within => return Err(EvalError::Fallback("WITHIN reads the host's clock".into())),
    })
}

/// `compareValues`' `within`: `left`'s instant is at most `right` old as of
/// `now` (epoch ms, the host clock's answer). A left that reads as no
/// instant, or a right that reads as no duration, is false, never thrown.
pub fn within(left: &Js, right: &Js, now: f64) -> bool {
    match (to_epoch_ms(left), duration_to_ms(right)) {
        (Some(ts), Some(ms)) => now - ts <= ms,
        _ => false,
    }
}

/// `durationToMs`: a number is milliseconds already (finite only); a text
/// is `/^(\d+(?:\.\d+)?)\s*([smhdw])$/i` once trimmed; anything else none.
fn duration_to_ms(spec: &Js) -> Option<f64> {
    let text = match spec {
        Js::Number(n) => return n.is_finite().then_some(*n),
        Js::String(s) => s.as_str().to_string(),
        _ => return None,
    };
    let text = js::trim(&text);
    let unit = text.chars().last()?;
    let per = match unit.to_ascii_lowercase() {
        's' => 1_000.0,
        'm' => 60_000.0,
        'h' => 3_600_000.0,
        'd' => 86_400_000.0,
        'w' => 604_800_000.0,
        _ => return None,
    };
    let amount = text[..text.len() - unit.len_utf8()].trim_end_matches(char::is_whitespace);
    let (whole, fraction) = match amount.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (amount, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || fraction.is_some_and(|f| !digits(f)) {
        return None;
    }
    amount.parse::<f64>().ok().map(|n| n * per)
}

/// Order-insensitive equality of two lists as sets (SameValueZero members).
fn set_equals(a: &[Js], b: &[Js]) -> bool {
    if a.is_empty() && b.is_empty() {
        return true;
    }
    let distinct = |items: &[Js]| {
        let mut seen: Vec<&Js> = Vec::new();
        for item in items {
            if !seen.iter().any(|s| js::same_value_zero(s, item)) {
                seen.push(item);
            }
        }
        seen.len()
    };
    if distinct(a) != distinct(b) {
        return false;
    }
    a.iter().all(|v| b.iter().any(|w| js::same_value_zero(v, w)))
}

/// A finite number, or a numeric text: what orders numerically.
fn to_finite_number(value: &Js) -> Option<f64> {
    match value {
        Js::Number(n) => n.is_finite().then_some(*n),
        Js::String(s) if !js::trim(s.as_str()).is_empty() => Some(js::string_to_number(s.as_str())).filter(|n| n.is_finite()),
        _ => None,
    }
}

/// `toEpochMs`: `new Date(value).getTime()` for what is not a number, a
/// finite number as itself; `None` for NaN.
pub(crate) fn to_epoch_ms(value: &Js) -> Option<f64> {
    match value {
        Js::Undefined | Js::Null => None,
        Js::Number(n) => n.is_finite().then_some(*n),
        // `new Date(true)` is the instant 1 ms after the epoch.
        Js::Bool(b) => Some(f64::from(u8::from(*b))),
        // An object or a list is read as its `String()`.
        other => js_date::parse(&other.to_js_string()),
    }
}

/// `relationalOrder`: numerically when both are numbers (or numeric
/// texts), else chronologically when both read as dates, else as text when
/// both are texts; `None` when the two do not order.
fn relational_order(left: &Js, right: &Js) -> Option<f64> {
    if let (Some(l), Some(r)) = (to_finite_number(left), to_finite_number(right)) {
        return Some(js::math_sign(l - r));
    }
    if let (Some(l), Some(r)) = (to_epoch_ms(left), to_epoch_ms(right)) {
        return Some(js::math_sign(l - r));
    }
    match (left, right) {
        (Js::String(l), Js::String(r)) => Some(match l.as_str().cmp(r.as_str()) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        }),
        _ => None,
    }
}

/// `isNullLiteral`: the `null` literal as written.
pub fn is_null_literal(expr: &Expression) -> bool {
    matches!(expr, Expression::Static { value: movement_parser::lowering::expression::StaticValue::Null })
}

/// `evaluatePredicate`: a pure predicate over leaf names `read` answers
/// (absent for a name it does not know). The
/// engine evaluates through `eval`, whose semantics this mirrors; adapters
/// filter through this.
pub fn evaluate_predicate(expr: &Expression, read: &dyn Fn(&str) -> Js) -> Result<Js, EvalError> {
    ready(evaluate_predicate_with(expr, read, PredicateOptions { ask: None, read_field: None, call: None }))
}

/// A comparison `compare_values` handed back, being answered by the host.
pub type Comparing<'p> = Pin<Box<dyn Future<Output = Result<bool, EvalError>> + 'p>>;

/// What answers a comparison `compare_values` hands back.
pub type AskCompare<'p> = dyn Fn(FilterOperator, Js, Js) -> Comparing<'p> + 'p;

/// A call of a function no built-in answers, being answered by the host.
pub type Calling<'p> = Pin<Box<dyn Future<Output = Result<Js, EvalError>> + 'p>>;

/// What answers a call of a function no built-in answers: a plugin, by the
/// name the predicate writes it under, with its arguments' values.
pub type AskCall<'p> = dyn Fn(&str, Vec<Js>) -> Calling<'p> + 'p;

/// What a predicate's comparisons read beyond their operands: what answers
/// one `compare_values` hands back (`WITHIN`, which reads the wall clock),
/// where given — a run asks the TypeScript member, and the walk resumes
/// where it asked.
#[derive(Clone, Copy)]
pub struct PredicateOptions<'p> {
    pub ask: Option<&'p AskCompare<'p>>,
    /// What answers a hop's alias read (`field_only`), where the names `read`
    /// answers are a scope's, and so may be variables of the same text
    /// (`m.email == email`). Absent, `read` answers it: a record's own
    /// fields, which is all `read` knows.
    pub read_field: Option<&'p dyn Fn(&str) -> Js>,
    /// What answers a call of a function that is no built-in (a listen's
    /// filter calling a pure plugin). Absent, such a call is not evaluated
    /// here.
    pub call: Option<&'p AskCall<'p>>,
}

/// `evaluatePredicate`, its comparisons as `options` say.
pub fn evaluate_predicate_with<'p>(
    expr: &'p Expression,
    read: &'p dyn Fn(&str) -> Js,
    options: PredicateOptions<'p>,
) -> Pin<Box<dyn Future<Output = Result<Js, EvalError>> + 'p>> {
    Box::pin(async move { predicate_in_place(expr, read, options).await })
}

async fn predicate_in_place<'p>(expr: &'p Expression, read: &'p dyn Fn(&str) -> Js, options: PredicateOptions<'p>) -> Result<Js, EvalError> {
    let eval = |e: &'p Expression| evaluate_predicate_with(e, read, options);
    Ok(match expr {
        Expression::Static { value } => static_value(value),
        Expression::Property { property_type_id, field_only: true } | Expression::EdgeProperty { property_type_id, field_only: true } => {
            options.read_field.unwrap_or(read)(property_type_id)
        }
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => read(property_type_id),
        Expression::AliasRef { name } => read(name),
        Expression::Meta { key } => read(&format!("@{key}")),
        // A zero-step walk (`t.\`field\``) is a leaf the caller read
        // already, under its `t.field` key.
        Expression::Traverse { steps, .. } if steps.is_empty() => read(&leaf_read_key(expr)),
        Expression::List { elements } => {
            let mut items = Vec::new();
            for element in elements {
                match element {
                    ListElement::Expression(e) => items.push(eval(e).await?),
                    ListElement::Spread(spread) => match eval(&spread.expression).await? {
                        Js::Array(list) => items.extend(list.items().iter().cloned()),
                        other => {
                            let what = if other.is_nullish() { "null" } else { other.type_of() };
                            return Err(EvalError::error(format!("'...' spreads a list into a list, and this value is {what}")));
                        }
                    },
                }
            }
            Js::array(items)
        }
        // A record written in place (a pure plugin's options): only the
        // judge reads one (`judged_leaf_reads`), as a run evaluates it.
        Expression::Object { entries } => {
            let mut object = js::JsObject::new();
            for member in entries {
                match member {
                    ObjectMember::Entry { key, value } => object.set(crate::js_string::of_program(key).into_owned(), eval(value).await?),
                    ObjectMember::Spread(spread) => crate::eval::spread_keys(&eval(&spread.expression).await?, &mut object)?,
                }
            }
            Js::object(object)
        }
        Expression::Concat { parts } => {
            let mut text = String::new();
            for part in parts {
                let v = eval(part).await?;
                if !v.is_nullish() {
                    text.push_str(&v.to_js_string());
                }
            }
            Js::str(text)
        }
        Expression::Conditional { condition, then, else_ } => {
            if eval(condition).await?.truthy() { eval(then).await? } else { eval(else_).await? }
        }
        Expression::Compare { op, left, right } => {
            // Both sides are read first, as the TypeScript does.
            let l = eval(left).await?;
            let r = eval(right).await?;
            Js::Bool(if is_null_literal(left) {
                compare_to_null(*op, &r)
            } else if is_null_literal(right) {
                compare_to_null(*op, &l)
            } else {
                match (compare_values(&l, *op, &r), options.ask) {
                    (Err(EvalError::Fallback(_)), Some(ask)) => ask(*op, l, r).await?,
                    (other, _) => other?,
                }
            })
        }
        Expression::Logical { op, operands } => {
            let wanted = matches!(op, LogicalOp::Or);
            for operand in operands {
                if eval(operand).await?.truthy() == wanted {
                    return Ok(Js::Bool(wanted));
                }
            }
            Js::Bool(!wanted)
        }
        Expression::Not { expression } => Js::Bool(!eval(expression).await?.truthy()),
        Expression::Negate { expression } => Js::Number(-eval(expression).await?.to_number()),
        Expression::Arithmetic { op, left, right } => {
            let l = eval(left).await?.to_number();
            let r = eval(right).await?.to_number();
            arithmetic(*op, l, r)
        }
        Expression::At { expression, index } => {
            let value = eval(expression).await?;
            let index = eval(index).await?.to_number();
            at_index(&value, index)
        }
        // A field of a call's answer (`team.userFor(e)?.Level`): absent
        // where the answer is none.
        Expression::Field { expression, field, .. } => match read_on(eval(expression).await?, &[field.as_str()]) {
            value if value.is_nullish() => Js::Null,
            value => value,
        },
        Expression::Function { fn_, args } if crate::stdlib::is_builtin(fn_) => builtin(fn_, args, &eval).await?,
        Expression::Function { fn_, args } => {
            let Some(call) = options.call else {
                return Err(EvalError::Fallback(format!("{fn_} is no built-in, and nothing here answers a call of it")));
            };
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(eval(arg).await?);
            }
            call(fn_, values).await?
        }
        // A fold over a value the record in hand holds fetches nothing: it
        // is folded as a run folds it. An AI fold is the run's.
        Expression::Aggregate { fn_, expression, separator, written, .. } if *fn_ != AggregationFunction::Llm => {
            crate::eval::fold(*fn_, &eval(expression).await?, separator.as_deref(), written.as_deref())?
        }
        _ => return Err(EvalError::Fallback("not a pure predicate kind this unit evaluates".into())),
    })
}

/// A built-in a predicate calls, by its canonical name, as a run answers it
/// (crate::stdlib): with no run, nothing reads the run's pinned instant.
async fn builtin<'p, F>(id: &str, args: &'p [Expression], eval: &F) -> Result<Js, EvalError>
where
    F: Fn(&'p Expression) -> Pin<Box<dyn Future<Output = Result<Js, EvalError>> + 'p>>,
{
    // COALESCE short-circuits, as `??` does.
    if id == "coalesce" {
        for arg in args {
            let value = eval(arg).await?;
            if !value.is_nullish() {
                return Ok(value);
            }
        }
        return Ok(Js::Null);
    }
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        values.push(eval(arg).await?);
    }
    if crate::stdlib::FLAT.contains(&id) {
        crate::stdlib::apply_flat(id, &values)
    } else if crate::stdlib::is_namespaced(id) {
        crate::stdlib::apply_namespaced(id, &values, crate::stdlib::Surroundings { services: crate::env_services::current(), now: None, limits: Default::default() })
    } else {
        Err(EvalError::Fallback(format!("{id} is a built-in only a run evaluates")))
    }
}

/// `isPurePredicate` then `pureLeafReads`: the leaf read nodes a pure
/// predicate references, in traversal order (callers dedupe by
/// `leaf_read_key`); `None` for one that is not pure.
pub fn pure_leaf_reads(expr: &Expression) -> Option<Vec<&Expression>> {
    let mut leaves = Vec::new();
    leaf_reads(expr, &mut leaves, false).then_some(leaves)
}

/// `pure_leaf_reads`, the arguments of the calls a listen's filter may hold
/// (a pure built-in's, a pure plugin's), what its folds fold and the members
/// of a record written in place read too: what the judge reads. A predicate holding a call or a fold is never one
/// a module takes, so no other reader admits one.
pub fn judged_leaf_reads(expr: &Expression) -> Option<Vec<&Expression>> {
    let mut leaves = Vec::new();
    leaf_reads(expr, &mut leaves, true).then_some(leaves)
}

fn leaf_reads<'e>(expr: &'e Expression, into: &mut Vec<&'e Expression>, calls: bool) -> bool {
    let all = |items: &'e [Expression], into: &mut Vec<&'e Expression>| items.iter().all(|e| leaf_reads(e, into, calls));
    let leaf_reads = |e: &'e Expression, into: &mut Vec<&'e Expression>| leaf_reads(e, into, calls);
    match expr {
        Expression::Static { .. } => true,
        Expression::Property { .. } | Expression::EdgeProperty { .. } | Expression::AliasRef { .. } | Expression::Meta { .. } => {
            into.push(expr);
            true
        }
        Expression::Traverse { steps, expression, .. } if steps.is_empty() => {
            if !matches!(expression.as_ref(), Expression::Property { .. } | Expression::EdgeProperty { .. } | Expression::AliasRef { .. }) && held_read(expr).is_none() {
                return false;
            }
            into.push(expr);
            true
        }
        Expression::List { elements } => elements.iter().all(|e| match e {
            ListElement::Expression(e) => leaf_reads(e, into),
            ListElement::Spread(spread) => leaf_reads(&spread.expression, into),
        }),
        Expression::Concat { parts } => all(parts, into),
        Expression::Conditional { condition, then, else_ } => {
            leaf_reads(condition, into) && leaf_reads(then, into) && leaf_reads(else_, into)
        }
        Expression::Compare { left, right, .. } | Expression::Arithmetic { left, right, .. } => leaf_reads(left, into) && leaf_reads(right, into),
        Expression::Logical { operands, .. } => all(operands, into),
        Expression::Not { expression } | Expression::Negate { expression } => leaf_reads(expression, into),
        Expression::At { expression, index } => leaf_reads(expression, into) && leaf_reads(index, into),
        Expression::Function { args, .. } if calls => all(args, into),
        // A record written in place is never sent to a module: a call's
        // options, read on arrival.
        Expression::Object { entries } if calls => entries.iter().all(|entry| match entry {
            ObjectMember::Entry { value, .. } => leaf_reads(value, into),
            ObjectMember::Spread(spread) => leaf_reads(&spread.expression, into),
        }),
        Expression::Field { expression, .. } if calls => leaf_reads(expression, into),
        Expression::Aggregate { fn_, expression, .. } if calls && *fn_ != AggregationFunction::Llm => leaf_reads(expression, into),
        _ => false,
    }
}

/// A read on past a field through the record it holds (`c.Current.Stage`):
/// the name it starts at, the field, and the members read on through what
/// the field holds, in order. `None` for any other read.
pub fn held_read(expr: &Expression) -> Option<(Option<&str>, &str, Vec<&str>)> {
    let Expression::Traverse { alias_root, steps, expression, .. } = expr else { return None };
    if !steps.is_empty() {
        return None;
    }
    let (field, members) = held_members(expression)?;
    Some((alias_root.as_deref(), field, members))
}

/// A read through a field into the record it holds (`Extra.Owner`, the
/// terminal of `c.Extra.Owner` or of a walk's `-[:E]->.Extra.Owner`): the
/// field, and the members read on through what it holds, in order.
pub fn held_members(read: &Expression) -> Option<(&str, Vec<&str>)> {
    let Expression::Traverse { alias_root: Some(field), steps: inner, expression: rest, .. } = read else { return None };
    if !inner.is_empty() {
        return None;
    }
    let mut members = Vec::new();
    let mut at = rest.as_ref();
    loop {
        match at {
            Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => {
                members.push(property_type_id.as_str());
                return Some((field.as_str(), members));
            }
            Expression::Traverse { alias_root: Some(member), steps, expression, .. } if steps.is_empty() => {
                members.push(member.as_str());
                at = expression;
            }
            _ => return None,
        }
    }
}

/// `value`'s members, read on one after another: absent past anything that
/// is not a map.
pub fn read_on(value: Js, members: &[&str]) -> Js {
    members.iter().fold(value, |value, member| match &value {
        Js::Object(object) => crate::js::object_property(object, member),
        _ => Js::Undefined,
    })
}

/// `leafReadKey`: the name a pure leaf read is resolved under and read back
/// by (`t.field` for a zero-step traversal, `@key` for an ambient). A read on
/// through a held record is keyed by its names as a list, so it is never
/// the key of a field whose name holds a dot.
pub fn leaf_read_key(leaf: &Expression) -> String {
    if let Some((root, field, members)) = held_read(leaf) {
        let names: Vec<&str> = [root.unwrap_or_default(), field].into_iter().chain(members).collect();
        return serde_json::to_string(&names).unwrap_or_default();
    }
    match leaf {
        Expression::AliasRef { name } => name.clone(),
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => property_type_id.clone(),
        Expression::Meta { key } => format!("@{key}"),
        Expression::Traverse { alias_root, expression, .. } => {
            let inner = match expression.as_ref() {
                Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => property_type_id.clone(),
                Expression::AliasRef { name } => name.clone(),
                Expression::Traverse { .. } => leaf_read_key(expression),
                _ => String::new(),
            };
            format!("{}.{inner}", alias_root.as_deref().unwrap_or(""))
        }
        _ => String::new(),
    }
}

/// `isPurePredicate` then `pureLeafReads(…).map(leafReadKey)`: the names a
/// pure predicate reads, in traversal order; `None` for one that is not pure.
pub fn pure_leaf_keys(expr: &Expression) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    leaf_keys(expr, &mut keys).then_some(keys)
}

fn leaf_keys(expr: &Expression, into: &mut Vec<String>) -> bool {
    fn all(items: &[Expression], into: &mut Vec<String>) -> bool {
        items.iter().all(|e| leaf_keys(e, into))
    }
    match expr {
        Expression::Static { .. } => true,
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => {
            into.push(property_type_id.clone());
            true
        }
        Expression::AliasRef { name } => {
            into.push(name.clone());
            true
        }
        Expression::Meta { key } => {
            into.push(format!("@{key}"));
            true
        }
        Expression::Traverse { steps, .. } if steps.is_empty() => {
            if !leaf_reads(expr, &mut Vec::new(), false) {
                return false;
            }
            into.push(leaf_read_key(expr));
            true
        }
        Expression::List { elements } => elements.iter().all(|e| match e {
            ListElement::Expression(e) => leaf_keys(e, into),
            ListElement::Spread(spread) => leaf_keys(&spread.expression, into),
        }),
        Expression::Concat { parts } => all(parts, into),
        Expression::Conditional { condition, then, else_ } => {
            leaf_keys(condition, into) && leaf_keys(then, into) && leaf_keys(else_, into)
        }
        Expression::Compare { left, right, .. } | Expression::Arithmetic { left, right, .. } => leaf_keys(left, into) && leaf_keys(right, into),
        Expression::Logical { operands, .. } => all(operands, into),
        Expression::Not { expression } | Expression::Negate { expression } => leaf_keys(expression, into),
        Expression::At { expression, index } => leaf_keys(expression, into) && leaf_keys(index, into),
        _ => false,
    }
}

/// `l op r` on two numbers: `/` and `%` by zero are null, and `%` keeps the
/// dividend's sign (as Rust's `%` does).
pub fn arithmetic(op: ArithmeticOp, l: f64, r: f64) -> Js {
    match op {
        ArithmeticOp::Add => Js::Number(l + r),
        ArithmeticOp::Sub => Js::Number(l - r),
        ArithmeticOp::Mul => Js::Number(l * r),
        ArithmeticOp::Div => if r == 0.0 { Js::Null } else { Js::Number(l / r) },
        ArithmeticOp::Rem => if r == 0.0 { Js::Null } else { Js::Number(l % r) },
    }
}

/// `AT(list, n)` on a list or a scalar: a non-integer index is null, a
/// scalar is a one-element list, a negative index counts from the end.
pub fn at_index(value: &Js, index: f64) -> Js {
    if !js::is_integer(index) {
        return Js::Null;
    }
    match value {
        Js::Array(list) => {
            let len = list.items().len() as f64;
            let resolved = if index < 0.0 { len + index } else { index };
            if resolved < 0.0 || resolved >= len { Js::Null } else { list.items()[resolved as usize].clone() }
        }
        Js::Undefined | Js::Null => Js::Null,
        other => if index == 0.0 || index == -1.0 { other.clone() } else { Js::Null },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::JsObject;

    fn s(text: &str) -> Js {
        Js::str(text)
    }

    /// V8 read `"item 3"` and `"item 12"` as dates; only ISO texts are dates.
    #[test]
    fn texts_that_only_v8_read_as_dates_compare_as_texts() {
        assert!(!compare_values(&s("item 3"), FilterOperator::Lt, &s("item 12")).unwrap());
        assert!(compare_values(&s("2026-03-05T10:00"), FilterOperator::Lt, &s("2026-03-05T10:00:01Z")).unwrap());
    }

    #[test]
    fn equality_is_strict_and_lists_compare_as_sets() {
        let eq = |a: &Js, b: &Js| compare_values(a, FilterOperator::Eq, b).unwrap();
        assert!(eq(&Js::array(vec![s("a"), s("b"), s("a")]), &Js::array(vec![s("b"), s("a")])));
        assert!(!eq(&Js::array(vec![s("a")]), &Js::array(vec![s("a"), s("b")])));
        assert!(eq(&Js::array(vec![]), &Js::array(vec![])));
        assert!(!eq(&s("0"), &Js::Number(0.0)));
        assert!(!eq(&Js::Undefined, &Js::Null));
        assert!(eq(&Js::array(vec![Js::Number(f64::NAN)]), &Js::array(vec![Js::Number(f64::NAN)])));
        assert!(!eq(&Js::object(JsObject::new()), &Js::object(JsObject::new())));
    }

    #[test]
    fn ordering_is_numeric_then_by_date_then_textual() {
        let gt = |a: Js, b: Js| compare_values(&a, FilterOperator::Gt, &b).unwrap();
        assert!(gt(s("10"), s("9")));
        assert!(gt(s(" 10 "), Js::Number(9.0)));
        assert!(gt(s("2026-03-12T10:00:00Z"), s("2026-03-12")));
        assert!(gt(s("banana"), s("apple")));
        assert!(!gt(s("b"), Js::Number(1.0)));
        assert!(gt(Js::Bool(true), Js::Bool(false)));
        assert!(!gt(Js::Null, Js::Number(-1.0)));
        // Both read as dates (V8's legacy parser: 2001-01-01 and 2002-01-01).
        assert!(!gt(s("a 1"), s("b 2")) && gt(s("b 2"), s("a 1")));
        assert!(gt(s("a 1"), s("Item 5 of 9")));
        // Only one does: as text.
        assert!(compare_values(&s("a 1"), FilterOperator::Lt, &s("b")).unwrap());
    }

    #[test]
    fn within_measures_an_instant_against_a_duration_from_now() {
        let now = 1_767_225_600_000.0; // 2026-01-01T00:00:00Z
        let within = |l: Js, r: Js| within(&l, &r, now);
        assert!(within(s("2025-12-30"), s("7d")));
        assert!(!within(s("2025-12-20"), s("7d")));
        assert!(within(s("2025-12-25T00:00:00Z"), s(" 1 W ")));
        assert!(within(s("2025-12-31T12:00:00Z"), s("0.5d")));
        assert!(within(Js::Number(now - 1_000.0), Js::Number(1_000.0)));
        assert!(within(s("2025-12-31T23:59:30Z"), s("30 s")));
        // The duration is `\d+(.\d+)?` then a unit, nothing else.
        for bad in ["7", "d", "7dd", "-7d", ".5d", "5.d", "7 days", "７d", "7ſ"] {
            assert!(!within(s("2025-12-31"), s(bad)), "{bad}");
        }
        assert!(!within(s("2025-12-31"), Js::Number(f64::INFINITY)));
        assert!(!within(s("not a date"), s("7d")));
        assert!(!within(Js::Null, s("7d")));
        // `new Date(true)` is 1 ms past the epoch.
        assert!(!within(Js::Bool(true), s("1d")));
        // A future instant is within any duration.
        assert!(within(s("2027-01-01"), s("1s")));
        assert!(matches!(compare_values(&s("x"), FilterOperator::Within, &s("1d")), Err(EvalError::Fallback(_))));
    }

    #[test]
    fn membership_uses_same_value_zero() {
        let nan = Js::Number(f64::NAN);
        assert!(compare_values(&nan, FilterOperator::In, &Js::array(vec![nan.clone()])).unwrap());
        assert!(compare_values(&s("seed round"), FilterOperator::Contains, &s("seed")).unwrap());
        assert!(!compare_values(&Js::Number(1.0), FilterOperator::Contains, &s("1")).unwrap());
        assert!(!compare_values(&s("x"), FilterOperator::In, &s("xyz")).unwrap());
    }

    #[test]
    fn contains_counts_letter_case() {
        // `Text.includes` lowers to `CONTAINS`, so this pins both.
        assert!(!compare_values(&s("Urgent memo"), FilterOperator::Contains, &s("urgent")).unwrap());
        assert!(!compare_values(&s("urgent memo"), FilterOperator::Contains, &s("Urgent")).unwrap());
        assert!(compare_values(&s("urgent memo"), FilterOperator::Contains, &s("urgent")).unwrap());
    }

    #[test]
    fn null_is_the_one_loose_comparison() {
        assert!(compare_to_null(FilterOperator::Eq, &Js::Undefined));
        assert!(compare_to_null(FilterOperator::Eq, &Js::Null));
        assert!(!compare_to_null(FilterOperator::Eq, &Js::Bool(false)));
        assert!(!compare_to_null(FilterOperator::Eq, &Js::Number(0.0)));
        assert!(!compare_to_null(FilterOperator::Gt, &Js::Null));
        assert!(compare_to_null(FilterOperator::Neq, &s("")));
    }

    #[test]
    fn evaluate_predicate_reads_through_the_scope() {
        let prop = |id: &str| Expression::Property { property_type_id: id.into(), field_only: false };
        let null = Expression::Static { value: movement_parser::lowering::expression::StaticValue::Null };
        let read = |name: &str| match name {
            "x" => Js::Number(5.0),
            "empty" => Js::Null,
            _ => Js::Undefined,
        };
        let is_null = |e: Expression| {
            evaluate_predicate(&Expression::Compare { op: FilterOperator::Eq, left: Box::new(e), right: Box::new(null.clone()) }, &read)
                .unwrap()
        };
        assert!(matches!(is_null(prop("missing")), Js::Bool(true)));
        assert!(matches!(is_null(prop("empty")), Js::Bool(true)));
        assert!(matches!(is_null(prop("x")), Js::Bool(false)));
        let negate = Expression::Negate { expression: Box::new(prop("x")) };
        assert!(matches!(evaluate_predicate(&negate, &read).unwrap(), Js::Number(n) if n == -5.0));
        let missing_eq_empty = Expression::Compare { op: FilterOperator::Eq, left: Box::new(prop("missing")), right: Box::new(prop("empty")) };
        assert!(matches!(evaluate_predicate(&missing_eq_empty, &read).unwrap(), Js::Bool(false)));
    }

    /// `Number.toPrecision` inside a walk's brackets: the hop's WHERE as the
    /// lowering writes it, decided over one record by the filter.
    #[test]
    fn to_precision_decides_a_walks_where() {
        use movement_parser::lowering::expression::{EdgeStep, TraversalStep};
        let walk = "co-[o:Orders WHERE Number.toPrecision(o.Amount, 1) > 3]->";
        let tree = movement_parser::expr::parse_expression(walk).unwrap();
        let Expression::Traverse { steps, .. } = movement_parser::lowering::lower_expression(&tree, walk).unwrap() else { panic!("not a walk") };
        let TraversalStep::Edge(EdgeStep { expression_filter: Some(filter), .. }) = &steps[0] else { panic!("no WHERE: {steps:?}") };
        let keeps = |amount: Js| {
            let read = move |name: &str| if name == "Amount" { amount.clone() } else { Js::Undefined };
            evaluate_predicate(filter, &read).unwrap()
        };
        // 3.06 is 3.1 to one place; 3.04 is 3; an absent amount is absent.
        assert!(matches!(keeps(Js::Number(3.06)), Js::Bool(true)));
        assert!(matches!(keeps(Js::Number(3.04)), Js::Bool(false)));
        assert!(matches!(keeps(Js::Null), Js::Bool(false)));
    }

    /// The refused `Number.round(x, places)` lowers with its places, and
    /// the run ignores them, as it always did: 3.4 rounds to 3.
    #[test]
    fn a_round_with_places_ignores_them() {
        use movement_parser::lowering::expression::{EdgeStep, TraversalStep};
        let walk = "co-[o:Orders WHERE Number.round(o.Amount, 1) > 3]->";
        let tree = movement_parser::expr::parse_expression(walk).unwrap();
        let Expression::Traverse { steps, .. } = movement_parser::lowering::lower_expression(&tree, walk).unwrap() else { panic!("not a walk") };
        let TraversalStep::Edge(EdgeStep { expression_filter: Some(filter), .. }) = &steps[0] else { panic!("no WHERE: {steps:?}") };
        let Expression::Compare { left, .. } = filter.as_ref() else { panic!("{filter:?}") };
        assert!(matches!(left.as_ref(), Expression::Function { fn_, args } if fn_ == "round" && args.len() == 2), "{left:?}");
        let read = |name: &str| if name == "Amount" { Js::Number(3.4) } else { Js::Undefined };
        assert!(matches!(evaluate_predicate(filter, &read).unwrap(), Js::Bool(false)));
    }

    #[test]
    fn remainder_and_division_by_zero() {
        assert!(matches!(arithmetic(ArithmeticOp::Rem, -7.0, 20.0), Js::Number(n) if n == -7.0));
        assert!(matches!(arithmetic(ArithmeticOp::Rem, 7.0, -3.0), Js::Number(n) if n == 1.0));
        assert!(matches!(arithmetic(ArithmeticOp::Rem, 7.0, 0.0), Js::Null));
        assert!(matches!(arithmetic(ArithmeticOp::Div, 7.0, -0.0), Js::Null));
    }
}
