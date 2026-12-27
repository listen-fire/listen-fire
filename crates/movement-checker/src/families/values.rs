//! The values family: what an expression does with its values — arithmetic,
//! comparison, absence, structured (`json`) values, enum literals, dict keys,
//! list and map spreads, ordering keys, `SORT`, and the order a fold reads.
//! Its codes (PORT.md has where the TypeScript raises each):
//!
//! - MOV_ABSENT_REQUIRED
//! - MOV_ARITH_NON_NUMERIC
//! - MOV_COMPARE_TYPE_MISMATCH
//! - MOV_DICT_KEY_NOT_TEXT
//! - MOV_DICT_UNKNOWN_KEY
//! - MOV_ENUM_EMPTY_DOMAIN
//! - MOV_ENUM_UNKNOWN_VALUE
//! - MOV_FOLD_NEEDS_ORDER
//! - MOV_JSON_OPAQUE
//! - MOV_LIST_MIXED
//! - MOV_LIST_NEVER_ABSENT
//! - MOV_LIST_SPREAD_NOT_A_LIST
//! - MOV_MAP_KEY_OVERWRITTEN
//! - MOV_MAP_SPREAD_NOT_KEYED
//! - MOV_ORDER_KEY_IMPURE
//! - MOV_ORDER_KEY_MULTI
//! - MOV_OWNED_VALUE_INVALID
//! - MOV_PRESENCE_TEST_CONSTANT
//! - MOV_PRESENCE_TEST_ON_TEXT
//! - MOV_SORT_KEY_ON_SCALAR
//! - MOV_SORT_KEY_ON_WALK
//! - MOV_SORT_NEEDS_KEY
//! - MOV_SORT_NOT_COLLECTION
//! - MOV_VALUE_UNLISTED
//!
//! The expression rules run from the type core's hooks (`observe` and the
//! named ones it calls mid-node); the statement rules (a write's absent
//! field, a collection operation's order) are the walk's, in `checker.rs`.

use movement_parser::catalog::types::OwnedFormat;
use movement_parser::catalog::written_type::string_literal;
use movement_parser::lowering::expression::{AggregationFunction, ArithmeticOp, Expression, FilterOperator, ListElement, LogicalOp, StaticValue};

use crate::codes;
use crate::families::calls::is_nested_call_name;
use crate::diagnostic::{Diagnostic, NeverAbsent, NeverAbsentAsk, Severity};
use crate::families::names::spell_name;
use movement_parser::ast::{ExprSlot, Span};
use movement_parser::tree::MExpr;
use crate::types::field::{
    BaseKind, CollectionOrder, Ty, base_kinds, collection_element_of, collection_order_of, comparison_category, spell_type,
    field_type_equals, is_list_never_absent, is_maybe_absent, may_be_absent, may_be_list_never_absent, is_record, may_be_closure, may_be_list, closure_not_data_message, members_comparable, strip_absent,
    union_members, unwrap_list, ComparisonCategory,
};
use crate::types::infer::Typing;
use movement_parser::surface::phrase::{spell_code, spell_word};
use crate::types::narrowing::{POSITION_SENTINEL, bare_name, direct_field_read, is_null_literal};
use crate::types::position::{Position, lookup_property_type};


/// Called by the type core after it types each expression node, children
/// first: `operands` are the direct operands' types in source order (an
/// arithmetic's two sides, a call's arguments, a concat's parts, a
/// conditional's condition, then and else).
pub fn observe(typing: &mut Typing, expr: &Expression, position: Option<&Position>, operands: &[Option<Ty>], _ty: Option<&Ty>) {
    match expr {
        Expression::Concat { parts } => {
            for part in operands {
                require_transparent(typing, part.as_ref(), "combined into text");
            }
            for (part, ty) in parts.iter().zip(operands) {
                refuse_file_in_text(typing, part, ty.as_ref());
            }
        }
        Expression::Arithmetic { op, left, right } => {
            let (l, r) = (operands[0].as_ref(), operands[1].as_ref());
            let left_opaque = require_transparent(typing, l, "used in arithmetic");
            let right_opaque = require_transparent(typing, r, "used in arithmetic");
            if (left_opaque && may_be_closure(l)) || (right_opaque && may_be_closure(r)) {
                return;
            }
            if let Some(message) = arithmetic_operands_message(*op, left, right, l, r) {
                typing.report(codes::ARITH_NON_NUMERIC, message);
                return;
            }
            let reader = NumberReader::Operator(arith_symbol(*op));
            if !left_opaque {
                refuse_absent_number(typing, left, l, &reader);
            }
            if !right_opaque {
                refuse_absent_number(typing, right, r, &reader);
            }
        }
        Expression::Negate { expression } => {
            let inner = operands[0].as_ref();
            let opaque = require_transparent(typing, inner, "negated");
            if opaque && may_be_closure(inner) {
                return;
            }
            if let Some(message) = negate_operand_message(inner) {
                typing.report(codes::ARITH_NON_NUMERIC, message);
            } else if !opaque {
                refuse_absent_number(typing, expression, inner, &NumberReader::Negate);
            }
        }
        Expression::Compare { op, left, right } => {
            let (l, r) = (operands[0].clone(), operands[1].clone());
            if typing.refuse_closure_operands(&[(left, l.as_ref()), (right, r.as_ref())], expr, "compared") {
                return;
            }
            check_compare_operands(typing, *op, left, right, l.as_ref(), r.as_ref());
        }
        Expression::Logical { op, operands: written } => {
            let pairs: Vec<(&Expression, Option<&Ty>)> = written.iter().zip(operands).map(|(o, t)| (o, t.as_ref())).collect();
            let spelled = match op {
                LogicalOp::And => "AND",
                LogicalOp::Or => "OR",
            };
            typing.refuse_closure_operands(&pairs, expr, &format!("joined by {}", spell_word(spelled)));
            for (operand, ty) in &pairs {
                refuse_list_condition(typing, operand, *ty);
            }
        }
        Expression::Not { expression } => {
            typing.refuse_closure_operands(&[(expression, operands[0].as_ref())], expr, &format!("negated by {}", spell_word("NOT")));
            refuse_list_condition(typing, expression, operands[0].as_ref());
        }
        Expression::Conditional { condition, .. } => {
            refuse_list_condition(typing, condition, operands[0].as_ref());
        }
        Expression::Traverse { .. } => {
            if let Some(name) = crate::types::narrowing::exists_subject(expr) {
                // A name that holds a block's or a walk's records is a list too.
                let held = typing.bare_name_type(name);
                if let Some(held) = held.as_ref().filter(|held| may_be_list_never_absent(held)) {
                    let subject = crate::slots::expression_of_text(&spell_name(name)).unwrap_or_else(|_| expr.clone());
                    report_list_null_test(typing, (&subject, held), true);
                } else {
                    report_constant_presence_test(typing, name, &typing.code(&format!("EXISTS({name})")), "always true");
                }
            }
        }
        Expression::At { expression, .. } => {
            if at_reads_record(typing, expression, operands[1].as_ref()).is_some() {
                return;
            }
            if !operands[0].as_ref().is_some_and(|inner| matches!(strip_absent(inner), Ty::Dict { .. })) {
                check_fold_order(typing, Fold::At, expression, position);
            }
        }
        Expression::Aggregate { fn_, expression, .. } => {
            let inner = operands[0].as_ref();
            // Retired (`sort`): refused by name, with the sort of its
            // members' type (families::typed_spelling), which is judged once
            // it is renamed.
            if *fn_ == AggregationFunction::Sort {
                return;
            }
            check_fold_order(typing, Fold::Aggregate(*fn_), expression, position);
            let element = inner.map(unwrap_list);
            match fn_ {
                // Retired (`List.sum` and the rest): refused by name, with
                // the rewrite its members allow (families::typed_spelling).
                // What replaces each skips an absent member.
                AggregationFunction::Sum | AggregationFunction::Avg => {
                    require_transparent(typing, element.as_ref(), "added up");
                }
                AggregationFunction::Join => {
                    require_transparent(typing, element.as_ref(), "joined into text");
                }
                AggregationFunction::Min | AggregationFunction::Max => {
                    require_transparent(typing, element.as_ref(), "ordered");
                }
                _ => {}
            }
        }
        // Removed in 0.17, with no successor: refused here, once, by its
        // kind in the tree. It has no type, and this refusal is its own
        // typing's, so nothing it is handed to refuses it again
        // (`members::one_value_handed_on`); its settings need no rule.
        Expression::Llm { .. } => typing.report(codes::V5_SPELLING, AI_REMOVED),
        _ => {}
    }
}

/// A call's value rules, before any other rule reads it: `ISNULL(x)` of a
/// text asks the wrong question.
pub fn observe_call(typing: &mut Typing, function: &str, args: &[Expression], position: Option<&Position>) {
    if function == "isnull" && args.len() == 1 {
        refuse_text_presence_test(typing, &args[0], PresenceAsk::Absent);
    }
    for index in crate::types::list_functions::read_by_place(function) {
        if let Some(argument) = args.get(*index) {
            check_list_function_order(typing, function, argument, position);
        }
    }
    check_whole_number_literal(typing, function, args);
}

/// A list function that reads its list by the place of its members, given a
/// list that comes back in no order: there is no first member to take.
fn check_list_function_order(typing: &mut Typing, function: &str, argument: &Expression, position: Option<&Position>) {
    let (order, subject) = collection_ordering(typing, argument, position);
    if order != CollectionOrder::Unordered {
        return;
    }
    let call = movement_parser::surface::phrase::spell_code(&function.to_ascii_uppercase());
    let named = subject.as_ref().map_or("this collection".to_string(), |s| format!("'{s}'"));
    let sort = "sort the list first (`Number.sort(list)`, `Text.sort(list)`)";
    let order_by_fix = match &subject {
        Some(subject) if matches!(argument, Expression::Traverse { steps, .. } if !steps.is_empty()) => format!(" Order the hop (`-[:{subject} ORDER BY `…` DESC]->`), or {sort}."),
        _ => format!(" Order the traversal it came from, or {sort}."),
    };
    typing.report(
        codes::FOLD_NEEDS_ORDER,
        format!("{call} reads a list by the place of its members, and {named} comes back in no particular order — the same line would give different members run to run.{order_by_fix}"),
    );
}

/// A count, a size or a position written with a fraction is no whole number
/// of members or characters: refused where it is written. One worked out
/// fails the run.
fn check_whole_number_literal(typing: &mut Typing, function: &str, args: &[Expression]) {
    let of_a_list = crate::types::list_functions::whole_number_args(function);
    let (indices, counted) = if of_a_list.is_empty() {
        (crate::types::text_functions::whole_number_args(function), "a count, a length or a place in a text")
    } else {
        (of_a_list, "a count, a size or a place in a list")
    };
    for index in indices {
        let Some(Expression::Static { value: StaticValue::Number(written) }) = args.get(*index) else { continue };
        if written.0.fract() == 0.0 {
            continue;
        }
        let call = movement_parser::surface::phrase::spell_code(&function.to_ascii_uppercase());
        typing.report(
            codes::STDLIB_ARG_INVALID,
            format!("{call} takes a whole number here — {counted} — and {} has a fraction", movement_parser::util::js::number_to_string(written.0)),
        );
    }
}

/// `AT` off a record by a key (anything but a number): a record is no map, so
/// the key would reach the engine's own object, never a field. Asked of the
/// value's structure, so a record in any arm of a choice is one.
fn at_reads_record(typing: &Typing, operand: &Expression, index_ty: Option<&Ty>) -> Option<crate::types::field::HeldHandle> {
    let record = typing.handle_held_by(operand, &crate::types::field::HeldWalk::files_only())?;
    (record.steps.is_empty() && !matches!(strip_absent(index_ty.unwrap_or(&Ty::Absent)), Ty::Number)).then_some(record)
}

/// The type core's `at` case asks this first: true when it refused the read
/// (`AT_RECORD_KEY`), which then has no type.
pub fn refuse_record_key(typing: &mut Typing, operand: &Expression, index: &Expression, index_ty: Option<&Ty>) -> bool {
    let Some(record) = at_reads_record(typing, operand, index_ty) else { return false };
    let name = typing.bare_name_of(operand).unwrap_or("r").to_string();
    let key = match index {
        Expression::Static { value: StaticValue::String(key) } => Some(key.clone()),
        _ => None,
    };
    let read = format!("{}.{}", quote_name(&name), key.as_deref().map_or_else(|| "`Name`".to_string(), quote_name));
    let said = match &key {
        Some(key) => format!("'{key}' is not a key it holds"),
        None => "its fields are not keys to look up".to_string(),
    };
    typing.report(
        codes::AT_RECORD_KEY,
        format!(
            "AT looks up a list's slot or a map's key, and this {} a record — {said}. Read a field with a dot ({read}), or build a map of the fields you need ({{ name: {}.`Name`, … }}) and look the key up in that",
            if record.may { "may be" } else { "is" },
            quote_name(&name)
        ),
    );
    true
}

/// `AT` off one record by a position (`s[0]`, `s` a walk that holds one
/// record or none): the read is no list, so there is no position to pick.
/// True when it refused the read, which then has no type.
pub fn refuse_record_index(typing: &mut Typing, operand_ty: Option<&Ty>, index_ty: Option<&Ty>) -> bool {
    let (Some(operand_ty), Some(Ty::Number)) = (operand_ty, index_ty.map(strip_absent)) else { return false };
    if !matches!(strip_absent(operand_ty), Ty::Record(_)) {
        return false;
    }
    typing.report(
        codes::AT_RECORD_KEY,
        format!(
            "a pick by position ([0]) takes a member of a list, and this {} — not a list, so there is no position to pick. Use the record as it is, and read a field off it with ?. where it may be absent (?.`Name`)",
            if is_maybe_absent(Some(operand_ty)) { "holds one record or none" } else { "is one record" }
        ),
    );
    true
}

/// `refuseFileInText`: a file, or one arm that may be
/// one, has no text form but the one READ gives.
fn refuse_file_in_text(typing: &mut Typing, part: &Expression, ty: Option<&Ty>) {
    let may = typing.may_hold_type(part);
    let holds_file = |t: Option<&Ty>| t.is_some_and(|t| crate::types::field::base_kinds(t).contains(&crate::types::field::BaseKind::File));
    if !holds_file(ty) && !holds_file(may.as_ref()) {
        return;
    }
    let definite = ty.is_some_and(|t| matches!(strip_absent(t), Ty::File));
    typing.report(
        codes::FILE_IN_TEXT,
        format!(
            "this {} a file, and a file is not text, so it can't be combined into text — its text is READ(f) ('${{READ(f) ?? \"\"}}'), or write the file into a field that holds files",
            if definite { "is" } else { "may be" }
        ),
    );
}

// ── Structured values ──

/// What MOV_JSON_OPAQUE says a JSON value is; a message about a list of them
/// says the same.
pub const JSON_SHAPELESS: &str = "a structured value and nothing describes its shape";

/// `checkJsonOpaque`: a structured value nothing describes, `operation`ed.
pub fn json_opaque_message(ty: Option<&Ty>, operation: &str) -> Option<String> {
    let ty = ty?;
    if !base_kinds(ty).contains(&BaseKind::Json) {
        return None;
    }
    // A record held as a value is described, field by field: what it can't
    // be is one value as a whole.
    if let Ty::HeldRecord(_) = strip_absent(ty) {
        return Some(format!(
            "{} is a record held as a value, and it can't be {operation} as a whole — read the fields you mean off it (`c.Current.Stage`)",
            spell_type(strip_absent(ty))
        ));
    }
    Some(format!(
        "{} is {JSON_SHAPELESS}, so it can't be {operation} — pass it through unchanged into a json field instead",
        spell_type(strip_absent(ty))
    ))
}

/// `checkRecordAsValue`: a record where a value is required.
pub fn record_as_value_message(ty: Option<&Ty>, operation: &str) -> Option<String> {
    let ty = ty?;
    if !base_kinds(ty).contains(&BaseKind::Record) {
        return None;
    }
    Some(format!(
        "{} is a record, not a value, so it can't be {operation} — read a field off it ('c.`Name`'), or walk it in a block ('c-[x:edge]-> {{ … }}')",
        spell_type(strip_absent(ty))
    ))
}

/// Whether `require_transparent` refuses a value of type `ty`.
pub fn refused_as_value(ty: Option<&Ty>) -> bool {
    may_be_closure(ty) || json_opaque_message(ty, "").is_some() || record_as_value_message(ty, "").is_some()
}

/// Whether the text rule (`observe`'s Concat arm) refuses a part of type
/// `ty` already: what `require_transparent` refuses, and a file. The typed
/// rewrite of a `Text.concat` argument (families::typed_spelling) leaves
/// such a part to it, so the part draws one diagnostic.
pub fn refused_in_text(ty: Option<&Ty>) -> bool {
    refused_as_value(ty) || ty.is_some_and(|ty| base_kinds(ty).contains(&BaseKind::File))
}


/// `requireTransparent`: a value an operation reads must be one it can read —
/// not a closure, not a structured value nothing describes, not a
/// record. True when it was refused.
pub fn require_transparent(typing: &mut Typing, ty: Option<&Ty>, operation: &str) -> bool {
    if may_be_closure(ty) {
        typing.report(codes::CLOSURE_NOT_DATA, closure_not_data_message(&format!("a value {operation} is")));
        return true;
    }
    if let Some(message) = json_opaque_message(ty, operation) {
        typing.report(codes::JSON_OPAQUE, message);
        return true;
    }
    if let Some(message) = record_as_value_message(ty, operation) {
        typing.report(codes::RECORD_NOT_A_VALUE, message);
        return true;
    }
    false
}

// ── Arithmetic ──

fn arith_symbol(op: ArithmeticOp) -> &'static str {
    match op {
        ArithmeticOp::Add => "+",
        ArithmeticOp::Sub => "-",
        ArithmeticOp::Mul => "*",
        ArithmeticOp::Div => "/",
        ArithmeticOp::Rem => "%",
    }
}

/// `checkArithmeticOperands`.
fn arithmetic_operands_message(op: ArithmeticOp, left: &Expression, right: &Expression, l: Option<&Ty>, r: Option<&Ty>) -> Option<String> {
    let sides = [("left", l), ("right", r)];
    if sides.iter().any(|(_, t)| t.is_some_and(|t| base_kinds(t).contains(&BaseKind::Json))) {
        return None;
    }
    let offenders: Vec<(&str, &Ty)> = sides
        .iter()
        .filter_map(|(label, t)| t.filter(|t| !crate::types::field::never_arrives(t) && base_kinds(t).iter().any(|k| *k != BaseKind::Number)).map(|t| (*label, t)))
        .collect();
    if offenders.is_empty() {
        return None;
    }
    let described: Vec<String> = offenders.iter().map(|(_, t)| spell_type(strip_absent(t))).collect();
    let symbol = arith_symbol(op);
    let subject = if offenders.len() == 1 {
        format!("the {} side of '{symbol}' is {}", offenders[0].0, described[0])
    } else if described[0] == described[1] {
        format!("both sides of '{symbol}' are {}", described[0])
    } else {
        format!("the left side of '{symbol}' is {} and the right side is {}", described[0], described[1])
    };
    let kinds: Vec<BaseKind> = offenders.iter().flat_map(|(_, t)| base_kinds(t)).collect();
    let whole = Expression::Arithmetic { op, left: Box::new(left.clone()), right: Box::new(right.clone()) };
    // A list is not written into text (MOV_TEXT_PART_LIST): no
    // interpolation of one is offered.
    let a_list = offenders.iter().any(|(_, t)| may_be_list(t));
    Some(format!("An arithmetic operation requires numeric operands — {subject}.{}", arithmetic_hint(op, &whole, &kinds, a_list)))
}

fn arithmetic_hint(op: ArithmeticOp, whole: &Expression, offending: &[BaseKind], a_list: bool) -> String {
    if offending.contains(&BaseKind::Text) {
        if op != ArithmeticOp::Add {
            return " Read it with `(Number.parse(…) ?? 0)` if it holds a number.".to_string();
        }
        if a_list {
            return " Build the string with \"${…}\" interpolation instead, a list joined with `Text.join` first.".to_string();
        }
        return match interpolation_rewrite(whole) {
            Some(rewritten) => format!(" Build the string with \"${{…}}\" interpolation instead: {rewritten}."),
            None => " Build the string with \"${…}\" interpolation instead.".to_string(),
        };
    }
    if offending.contains(&BaseKind::Date) || offending.contains(&BaseKind::Datetime) {
        if op == ArithmeticOp::Sub {
            return " Count the days from one date to another with DATE.DAYS_BETWEEN(from, to), or shift a date with DATE.ADD_DAYS(date, days).".to_string();
        }
        return " Shift a date with DATE.ADD_DAYS(date, days) instead.".to_string();
    }
    String::new()
}

/// `interpolationRewrite`: the `+` chain as one interpolated string.
fn interpolation_rewrite(expr: &Expression) -> Option<String> {
    fn walk(e: &Expression, parts: &mut Vec<String>) -> bool {
        if let Expression::Arithmetic { op: ArithmeticOp::Add, left, right } = e {
            return walk(left, parts) && walk(right, parts);
        }
        if let Some(literal) = literal_text(e) {
            parts.push(literal);
            return true;
        }
        match operand_source(e) {
            Some(source) => {
                parts.push(format!("${{{source}}}"));
                true
            }
            None => false,
        }
    }
    let mut parts = Vec::new();
    walk(expr, &mut parts).then(|| format!("\"{}\"", parts.concat()))
}

fn literal_text(expr: &Expression) -> Option<String> {
    let Expression::Static { value } = expr else { return None };
    match value {
        StaticValue::Null => None,
        StaticValue::String(s) => (!(s.contains('"') || s.contains('\\') || s.contains('\n') || s.contains("${"))).then(|| s.clone()),
        StaticValue::Number(n) => Some(movement_parser::util::js::number_to_string(n.0)),
        StaticValue::Bool(b) => Some(b.to_string()),
    }
}


pub(crate) fn operand_source(expr: &Expression) -> Option<String> {
    match expr {
        // A nested call's binding (`f(x).Score`, or a `map(…)` handed to a
        // function) is a name the author never wrote.
        Expression::Property { property_type_id, .. } if !is_nested_call_name(property_type_id) => Some(quote_name(property_type_id)),
        Expression::Meta { key } => Some(format!("@{key}")),
        Expression::AliasRef { name } if !is_nested_call_name(name) => Some(quote_name(name)),
        Expression::Traverse { alias_root: Some(root), steps, expression, .. } if steps.is_empty() && !is_nested_call_name(root) => match &**expression {
            Expression::Property { property_type_id, .. } => Some(format!("{}.{}", quote_name(root), quote_name(property_type_id))),
            _ => None,
        },
        _ => None,
    }
}

/// What reads a number, for `absent_number_message` (`NumberReader`).
pub enum NumberReader<'a> {
    Operator(&'a str),
    Negate,
    Param { builtin: &'a str, param: &'a str },
}

/// `absentNumberMessage`: a number that may be absent is
/// refused wherever a number is computed from it, as TypeScript refuses
/// `n + 1` on `number | undefined` — the engine reads an absent value as 0
/// there (or answers nothing), so the run would compute a number nobody
/// meant, silently. The remedy is written from the author's own operand when
/// it is printable.
fn absent_number_message(ty: &Ty, source: Option<&str>, call: Option<&str>, reader: &NumberReader) -> String {
    let shown = spell_type(ty);
    let subject = match (source, call) {
        (Some(s), _) => format!("'{s}' may be absent"),
        (None, Some(call)) => format!("'{call}' may answer nothing"),
        (None, None) => "This value may be absent".to_string(),
    };
    let needs = match reader {
        NumberReader::Operator(op) => format!("'{op}' needs a number on both sides (it reads an absent value as 0)"),
        NumberReader::Negate => "unary '-' needs a number (it reads an absent value as 0)".to_string(),
        NumberReader::Param { builtin, param } => format!("{builtin}'s '{param}' takes a number"),
    };
    let remedy = match source {
        Some(s) => format!("Guard it ('if ({s} != null) {{ … }}'), or fall back to a value that is always there ('{s} ?? 0')"),
        None => "Guard it with a '!= null' test, or fall back to a value that is always there ('… ?? 0')".to_string(),
    };
    format!("{subject} ({shown}), and {needs}. {remedy}.")
}

/// `refuseAbsentNumber`: a number computed from a value that
/// may be absent is refused; the older language reads the absent value as 0, and a
/// move up across 5 is warned of.
pub fn refuse_absent_number(typing: &mut Typing, operand: &Expression, ty: Option<&Ty>, reader: &NumberReader) {
    let Some(ty @ (Ty::MaybeAbsent(_) | Ty::Absent)) = ty else { return };
    let call = crate::types::narrowing::bare_name(operand)
        .and_then(|name| typing.hoisted.get(name))
        .and_then(|text| crate::families::calls::callee_written(text));
    let message = absent_number_message(ty, operand_source(operand).as_deref(), call.as_deref(), reader);
    report_absent_number(typing, message);
}

/// A text that may be absent, handed to a built-in that answers a test of
/// it (`Text.startsWith`): a test of no text has no answer, and one taken
/// as false would pass silently.
pub fn refuse_absent_text(typing: &mut Typing, operand: &Expression, ty: &Ty, builtin: &str, param: &str) {
    if !matches!(ty, Ty::MaybeAbsent(_) | Ty::Absent) {
        return;
    }
    let source = operand_source(operand);
    let subject = source.as_deref().map_or("This value may be absent".to_string(), |s| format!("'{s}' may be absent"));
    let remedy = match source.as_deref() {
        Some(s) => format!("Guard it ('if ({s} != null) {{ … }}'), or fall back to a text that is always there ('{s} ?? \"\"')"),
        None => "Guard it with a '!= null' test, or fall back to a text that is always there ('… ?? \"\"')".to_string(),
    };
    let builtin = movement_parser::surface::table::written(builtin);
    typing.report(codes::ABSENT_REQUIRED, format!("{subject} ({}), and {builtin}'s '{param}' takes text: a test of no text has no answer. {remedy}.", spell_type(ty)));
}

fn report_absent_number(typing: &mut Typing, message: String) {
    typing.report(codes::ABSENT_REQUIRED, message);
}

/// `checkNegateOperand`.
fn negate_operand_message(ty: Option<&Ty>) -> Option<String> {
    let ty = ty?;
    let kinds = base_kinds(ty);
    if kinds.contains(&BaseKind::Json) || kinds.iter().all(|k| *k == BaseKind::Number) {
        return None;
    }
    let hint = if kinds.contains(&BaseKind::Text) {
        " Read it with `(Number.parse(…) ?? 0)` if it holds a number."
    } else if kinds.contains(&BaseKind::Date) || kinds.contains(&BaseKind::Datetime) {
        " Shift a date with DATE.ADD_DAYS(date, days) instead."
    } else {
        ""
    };
    Some(format!(
        "An arithmetic operation requires numeric operands — the operand of unary '-' is {}.{hint}",
        spell_type(strip_absent(ty))
    ))
}

// ── Comparison ──

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompareRule {
    SameCategory,
    ElementWise,
    Duration,
    None,
}

fn compare_rule(op: FilterOperator) -> CompareRule {
    match op {
        FilterOperator::Eq | FilterOperator::Neq | FilterOperator::In | FilterOperator::Contains => CompareRule::ElementWise,
        FilterOperator::Gt | FilterOperator::Gte | FilterOperator::Lt | FilterOperator::Lte => CompareRule::SameCategory,
        FilterOperator::Within => CompareRule::Duration,
        FilterOperator::Exists => CompareRule::None,
    }
}

/// `describeFilterOp`.
pub fn describe_filter_op(op: FilterOperator) -> &'static str {
    match op {
        FilterOperator::Eq => "equals",
        FilterOperator::Neq => "not equals",
        FilterOperator::Contains => "contains",
        FilterOperator::Gt => ">",
        FilterOperator::Gte => ">=",
        FilterOperator::Lt => "<",
        FilterOperator::Lte => "<=",
        FilterOperator::Exists => "exists",
        FilterOperator::In => "in",
        FilterOperator::Within => "within",
    }
}

/// `checkCompareOperands`.
fn check_compare_operands(typing: &mut Typing, op: FilterOperator, left: &Expression, right: &Expression, l: Option<&Ty>, r: Option<&Ty>) {
    if is_null_literal(left) || is_null_literal(right) {
        check_null_comparison(typing, op, left, right, l, r);
        return;
    }
    if refuse_list_compared(typing, op, (left, l), (right, r)) {
        return;
    }
    match compare_rule(op) {
        CompareRule::None => {}
        CompareRule::Duration => {
            if let Some(l) = l.filter(|l| is_maybe_absent(Some(l))) {
                report_absent_in_comparison(typing, l);
            }
            check_within_duration(typing, right);
        }
        CompareRule::ElementWise => {
            let lu = l.map(unwrap_list);
            let ru = r.map(unwrap_list);
            check_comparable(typing, lu.as_ref(), ru.as_ref(), Compared { left, right, overlap: true, ordered: false });
            check_enum_literal_operand(typing, left, lu.as_ref(), (right, ru.as_ref()));
            check_enum_literal_operand(typing, right, ru.as_ref(), (left, lu.as_ref()));
            check_enum_list_operand(typing, left, ru.as_ref());
            check_enum_list_operand(typing, right, lu.as_ref());
        }
        CompareRule::SameCategory => {
            if require_transparent(typing, l, "ordered") || require_transparent(typing, r, "ordered") {
                return;
            }
            if let Some(l) = l.filter(|l| is_maybe_absent(Some(l))) {
                report_absent_in_comparison(typing, l);
            }
            if let Some(r) = r.filter(|r| is_maybe_absent(Some(r))) {
                report_absent_in_comparison(typing, r);
            }
            check_comparable(typing, l, r, Compared { left, right, overlap: false, ordered: true });
            check_enum_literal_operand(typing, left, l, (right, r));
            check_enum_literal_operand(typing, right, r, (left, l));
        }
    }
    check_owned_literal_operand(typing, left, r);
    check_owned_literal_operand(typing, right, l);
}


/// A list compared with one value (`==`, `!=`, an ordering): refused by the
/// mismatch rule, with families::list_for_one's remedy: where the other side
/// is the list's member type and the comparison `==` or `!=`, the membership
/// test first, and its fix (an ordering has none). A list on both sides is the rules' below,
/// and so is a side they refuse for what it is: a record, a JSON value.
/// True when it was refused.
fn refuse_list_compared(typing: &mut Typing, op: FilterOperator, (left, l): (&Expression, Option<&Ty>), (right, r): (&Expression, Option<&Ty>)) -> bool {
    let ordered = match op {
        FilterOperator::Eq | FilterOperator::Neq => false,
        FilterOperator::Gt | FilterOperator::Gte | FilterOperator::Lt | FilterOperator::Lte => true,
        FilterOperator::In | FilterOperator::Contains | FilterOperator::Within | FilterOperator::Exists => return false,
    };
    let (Some(l), Some(r)) = (l, r) else { return false };
    let (list, written, one) = match (may_be_list(l), may_be_list(r)) {
        (true, false) => (l, left, r),
        (false, true) => (r, right, l),
        _ => return false,
    };
    if is_record(Some(one)) || base_kinds(one).iter().any(|k| matches!(k, BaseKind::Json | BaseKind::Record)) {
        return false;
    }
    // A text that is none of a list of options' values can be no member of it:
    // the unknown option is the fault, and the membership test its remedy
    // would print is one the option check refuses.
    let one_written = if std::ptr::eq(written, left) { right } else { left };
    if !ordered
        && let Expression::Static { value: StaticValue::String(literal) } = one_written
        && let Some(member) = collection_element_of(list).filter(|_| matches!(list, Ty::List { .. } | Ty::Tuple { .. }))
        && let member @ Ty::Enum { .. } = strip_absent(&member)
        && let Some(found) = check_enum_literal(literal, member)
    {
        report_enum(typing, found);
        return true;
    }
    let joins = matches!(strip_absent(one), Ty::Text);
    let membership = (!ordered
        && matches!(list, Ty::List { .. } | Ty::Tuple { .. })
        // A list of nothing holds no member of that type to ask for.
        && collection_element_of(list).is_some_and(|member| !may_be_list(&member) && !crate::types::field::never_arrives(&member) && members_comparable(&member, strip_absent(one))))
    .then(|| (typing.hop_where.is_some(), matches!(op, FilterOperator::Neq)));
    let said = match membership {
        Some((in_walk, negated)) => crate::families::list_for_one::membership_remedy(&crate::families::list_for_one::generic_membership(in_walk, negated), crate::families::list_for_one::join_of(joins, list)),
        None => crate::families::list_for_one::remedy(crate::families::list_for_one::join_of(joins, list)),
    };
    let message = format!("Can't compare a {} to a {}: {said}", spell_type(l), spell_type(r));
    let mut diagnostic = crate::diagnostic::Diagnostic::error(codes::COMPARE_TYPE_MISMATCH, message, typing.span);
    if let Some((in_walk, negated)) = membership {
        let whole = Expression::Compare { op, left: Box::new(left.clone()), right: Box::new(right.clone()) };
        crate::families::list_for_one::mark_compared(&mut diagnostic, crate::diagnostic::ListCompared { whole, list_on_right: std::ptr::eq(written, right), in_walk, negated });
    }
    typing.diagnostics.push(diagnostic);
    true
}

/// A text literal compared with an owned scalar, alone or in a list written
/// in place (`t.Schedule IN ["0 9 * * 1"]`), is one its owner would take.
fn check_owned_literal_operand(typing: &mut Typing, operand: &Expression, other: Option<&Ty>) {
    let Some(other) = other.map(unwrap_list) else { return };
    let Ty::Owned(owned) = strip_absent(&other) else { return };
    let literals: Vec<&String> = match operand {
        Expression::Static { value: StaticValue::String(literal) } => vec![literal],
        Expression::List { elements } => elements
            .iter()
            .filter_map(|element| match element {
                ListElement::Expression(Expression::Static { value: StaticValue::String(literal) }) => Some(literal),
                _ => None,
            })
            .collect(),
        _ => return,
    };
    for literal in literals {
        if let Some(message) = owned_value_error(literal, owned, &|zone| typing.env.is_zone(zone)) {
            typing.report(codes::OWNED_VALUE_INVALID, message);
        }
    }
}

/// Why `literal` is not a value of `owned`, as its owner would say: a `Cron`
/// is a five-field schedule, a `Zone` a time zone the host knows, and any
/// other what the owner's allow pattern matches. `None` when it is one, or
/// when nothing here can tell (`is_zone` answers `None` without a zone
/// database).
pub fn owned_value_error(literal: &str, owned: &crate::types::field::OwnedScalar, is_zone: &dyn Fn(&str) -> Option<bool>) -> Option<String> {
    struct Known(bool);
    impl crate::host::ZoneLookup for Known {
        fn is_zone(&self, _zone: &str) -> bool {
            self.0
        }
    }
    let reason = match owned.format {
        Some(OwnedFormat::Cron) => crate::cron::cron_schedule_error(literal),
        Some(OwnedFormat::TimeZone) => is_zone(literal).and_then(|known| crate::host::time_zone_error(&Known(known), literal)),
        None => owned.allow_pattern.as_deref().filter(|pattern| pattern_matches(pattern, literal) == Some(false)).map(|pattern| format!("it does not match {pattern}")),
    }?;
    Some(format!("\"{literal}\" is not {}: {reason}", with_article(&owned.name)))
}

/// `noun` after the article its first letter takes: `a Cron`, `an InboxKey`.
pub fn with_article(noun: &str) -> String {
    format!("{} {noun}", article_for(noun))
}

/// `an` before a vowel letter, `a` before anything else.
pub fn article_for(noun: &str) -> &'static str {
    if noun.starts_with(['A', 'E', 'I', 'O', 'U', 'a', 'e', 'i', 'o', 'u']) { "an" } else { "a" }
}

/// The two sides of a comparison as written, whether a union on either
/// side need only share one member with the other (`overlap`), and whether
/// it orders them.
#[derive(Clone, Copy)]
struct Compared<'e> {
    left: &'e Expression,
    right: &'e Expression,
    overlap: bool,
    ordered: bool,
}

/// `checkComparable`: `overlap` for equality and membership, otherwise every
/// pair must order alike.
fn check_comparable(typing: &mut Typing, left: Option<&Ty>, right: Option<&Ty>, compared: Compared<'_>) {
    let overlap = compared.overlap;
    let (Some(left), Some(right)) = (left, right) else { return };
    if crate::types::field::never_arrives(left) || crate::types::field::never_arrives(right) {
        return;
    }
    if is_record(Some(left)) || is_record(Some(right)) {
        if !is_record(Some(left)) || !is_record(Some(right)) {
            report_compare_mismatch(typing, left, right, compared);
        }
        return;
    }
    if require_transparent(typing, Some(left), "compared") || require_transparent(typing, Some(right), "compared") {
        return;
    }
    let left_members = union_members(left);
    let right_members = union_members(right);
    if left_members.len() > 1 || right_members.len() > 1 {
        let pairs: Vec<bool> = left_members.iter().flat_map(|l| right_members.iter().map(move |r| members_comparable(l, r))).collect();
        let fits = if overlap { pairs.iter().any(|p| *p) } else { pairs.iter().all(|p| *p) };
        if !fits {
            report_compare_mismatch(typing, left, right, compared);
        }
        return;
    }
    let left_category = comparison_category(left);
    let right_category = comparison_category(right);
    if left_category == ComparisonCategory::Structural || right_category == ComparisonCategory::Structural {
        if !field_type_equals(left, right) {
            report_compare_mismatch(typing, left, right, compared);
        }
        return;
    }
    if !left_category.meets(right_category) {
        report_compare_mismatch(typing, left, right, compared);
    }
}

/// The mismatch, and its remedy: where one side is a value written as text
/// whose value itself compares with the other, that value
/// (families::value_itself); where one side is text, reading it as the
/// other's type.
fn report_compare_mismatch(typing: &mut Typing, left: &Ty, right: &Ty, compared: Compared<'_>) {
    let said = format!("Can't compare a {} to a {}", spell_type(left), spell_type(right));
    let (env, span) = (typing.env, typing.span);
    let mut type_of = |e: &Expression| Typing::new(env, span).infer(e);
    for (side, other) in [(compared.left, right), (compared.right, left)] {
        if let Some(found) = crate::families::value_itself::text_of(side, &mut type_of).filter(|found| members_comparable(strip_absent(&found.ty), strip_absent(other))) {
            // Only an ordering refuses a value that may be absent.
            let absent_refused = compared.ordered;
            let mut diagnostic = crate::diagnostic::Diagnostic::error(codes::COMPARE_TYPE_MISMATCH, format!("{said}: {}", found.said(absent_refused)), span);
            if found.offers_fix(absent_refused) {
                found.mark(&mut diagnostic, side);
            }
            typing.diagnostics.push(diagnostic);
            return;
        }
    }
    typing.report(codes::COMPARE_TYPE_MISMATCH, format!("{said}{}", read_as_the_other(left, right, compared.ordered)));
}

/// Text compared with a number, a date or a date and time: read as one
/// first, its parse function named, with a fallback where the comparison
/// orders (a parse is absent where the text reads as none).
fn read_as_the_other(left: &Ty, right: &Ty, ordered: bool) -> String {
    let other = match (strip_absent(left), strip_absent(right)) {
        (Ty::Text, other) | (other, Ty::Text) => other,
        _ => return ".".to_string(),
    };
    let parse = match other {
        Ty::Number => "NUMBER",
        Ty::Date => "DATE.PARSE",
        Ty::Datetime => "DATETIME.PARSE",
        _ => return ".".to_string(),
    };
    let parse = movement_parser::surface::table::spell(parse);
    let what = with_article(&spell_type(other));
    if ordered {
        format!(" — read the text as {what} first, with a fallback where it reads as none: `({parse}(…) ?? …)`")
    } else {
        format!(" — read the text as {what} first: `{parse}(…)`")
    }
}

fn report_absent_in_comparison(typing: &mut Typing, ty: &Ty) {
    typing.report(
        codes::ABSENT_REQUIRED,
        format!(
            "this side of the ordered comparison may be absent ({}) — it comes from a branch that might not have run, or an answer that might not be there. Ordering needs a value on both sides: fall back to something that always answers ('(… ?? 0)'), gate on it first ('r-[x:…]-> {{ … }}'), or test it with '==' and order inside that branch. (Equality itself is fine on a maybe-absent value — absent is simply never equal.)",
            spell_type(ty)
        ),
    );
}

/// `checkWithinDuration`.
fn check_within_duration(typing: &mut Typing, operand: &Expression) {
    let Expression::Static { value } = operand else { return };
    if let StaticValue::String(s) = value
        && is_duration(s)
    {
        return;
    }
    let shown = match value {
        StaticValue::String(s) => serde_json::to_string(s).unwrap_or_default(),
        StaticValue::Number(n) => movement_parser::util::js::number_to_string(n.0),
        StaticValue::Bool(b) => b.to_string(),
        StaticValue::Null => "null".to_string(),
    };
    typing.report(
        codes::COMPARE_TYPE_MISMATCH,
        format!("WITHIN takes a duration literal — a number with a unit, like 30d (days), 12h (hours), or 1w (weeks); got {shown}."),
    );
}

fn is_duration(s: &str) -> bool {
    let Some(unit) = s.chars().last() else { return false };
    let digits = &s[..s.len() - unit.len_utf8()];
    matches!(unit, 'd' | 'h' | 'w') && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// `checkEnumLiteralOperand`: a text literal compared to an enum is one of
/// its values.
fn check_enum_literal_operand(typing: &mut Typing, operand: &Expression, operand_ty: Option<&Ty>, (other, other_ty): (&Expression, Option<&Ty>)) {
    let Expression::Static { value: StaticValue::String(literal) } = operand else { return };
    if !matches!(operand_ty, Some(Ty::Text)) {
        return;
    }
    let Some(choices) = other_ty.and_then(choices_of) else { return };
    let Some(found) = check_enum_literal(literal, &choices) else { return };
    match (found.code, narrowed_away(typing, other, literal, &choices)) {
        (codes::ENUM_UNKNOWN_VALUE, Some(said)) => typing.report(codes::ENUM_UNKNOWN_VALUE, said),
        _ => report_enum(typing, found),
    }
}

/// The words for a text compared with a field of a name that an earlier
/// test narrowed so that the field can no longer hold it, though the name
/// as declared could: the comparison is always false because of that test.
fn narrowed_away(typing: &Typing, other: &Expression, literal: &str, choices: &Ty) -> Option<String> {
    let (root, field) = direct_field_read(other)?;
    let declared = lookup_property_type(typing.unnarrowed_root_type(&root).as_ref(), &field)?;
    let declared = choices_of(strip_absent(&declared))?;
    if check_enum_literal(literal, &declared).is_some() {
        return None;
    }
    let now = typing.root_type(&root)?;
    Some(format!(
        "\"{literal}\" can't be {root}.{field} here — an earlier test narrowed '{root}' to {}, whose {field} is {}, so this comparison is always false. Remove it, or make it before that test",
        crate::types::position::describe_position(&now),
        spell_type(choices)
    ))
}

/// A set of text choices, or a union of closed ones (`"A" | "B"` read off
/// one of several records) as the one set they make together.
fn choices_of(ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::Enum { .. } => Some(ty.clone()),
        Ty::Union(members) => {
            let mut options: Vec<String> = Vec::new();
            for member in members.iter() {
                let Ty::Enum { options: own, open: None } = member else { return None };
                options.extend(own.iter().filter(|option| !options.contains(option)).cloned().collect::<Vec<_>>());
            }
            Some(Ty::Enum { options, open: None })
        }
        Ty::Text
        | Ty::Number
        | Ty::Boolean
        | Ty::Date
        | Ty::Datetime
        | Ty::File
        | Ty::Json
        | Ty::Absent
        | Ty::Never
        | Ty::List { .. }
        | Ty::Tuple { .. }
        | Ty::Dict { .. }
        | Ty::Owned(_)
        | Ty::MaybeAbsent(_)
        | Ty::Branded { .. }
        | Ty::Record(_)
        | Ty::HeldRecord(_) => None,
    }
}

/// A list written in place against an enum (`x IN ["a", "b"]`, which is
/// `List.includes(["a", "b"], x)`): each text in it is one of the enum's
/// values, as a text compared with `==` is. A warning while the 0.12 pins
/// read: those releases admitted it, and the list's other values still
/// match, so a saved movement still runs as written. Refusing it is a
/// tightened rule, for a release of the next compatibility key.
fn check_enum_list_operand(typing: &mut Typing, operand: &Expression, other: Option<&Ty>) {
    let Some(enum_ty @ Ty::Enum { .. }) = other else { return };
    for found in enum_list_diagnostics(operand, enum_ty) {
        report_enum(typing, found);
    }
}

/// `check_enum_list_operand`'s findings for `operand`, when it is a list
/// written in place, against `enum_ty`.
fn enum_list_diagnostics(operand: &Expression, enum_ty: &Ty) -> Vec<EnumDiagnostic> {
    let Expression::List { elements } = operand else { return Vec::new() };
    let literals = elements.iter().filter_map(|element| match element {
        ListElement::Expression(Expression::Static { value: StaticValue::String(literal) }) => Some(literal),
        _ => None,
    });
    let mut found = Vec::new();
    for literal in literals {
        let Some(diagnostic) = check_enum_literal(literal, enum_ty) else { continue };
        // An enum with no values refuses the field, not each text.
        let whole_field = diagnostic.code == codes::ENUM_EMPTY_DOMAIN;
        found.push(EnumDiagnostic { severity: Some(diagnostic.severity.unwrap_or(Severity::Warning)), ..diagnostic });
        if whole_field {
            break;
        }
    }
    found
}

/// `checkNullComparison`.
fn check_null_comparison(typing: &mut Typing, op: FilterOperator, left: &Expression, right: &Expression, l: Option<&Ty>, r: Option<&Ty>) {
    if op != FilterOperator::Eq && op != FilterOperator::Neq {
        typing.report(
            codes::COMPARE_TYPE_MISMATCH,
            format!(
                "'{}' can't be used with null — null is the absence of a value, so only '==' and '!=' say anything about it.",
                describe_filter_op(op)
            ),
        );
        return;
    }
    let eq = op == FilterOperator::Eq;
    for (subject, subject_ty) in [(left, l), (right, r)] {
        if is_null_literal(subject) {
            continue;
        }
        // By the type alone, whatever the value's shape: a call, a deep
        // read, an index or a parenthesised value as much as a name.
        if let Some(ty) = subject_ty.filter(|ty| may_be_list_never_absent(ty)) {
            report_list_null_test(typing, (subject, ty), !eq);
            continue;
        }
        if refuse_text_presence_test(typing, subject, if eq { PresenceAsk::Absent } else { PresenceAsk::Present }) {
            continue;
        }
        // A call hoisted out of the slot is named by the text it was written
        // as, or "this value" where the slot holds none.
        let hoisted = bare_name(subject).filter(|name| is_nested_call_name(name));
        let Some(label) = subject_label(subject) else { continue };
        let op = if eq { "==" } else { "!=" };
        let (named, test) = match hoisted {
            None => (format!("'{label}'"), format!("'{label} {op} null'")),
            Some(name) => match typing.hoisted.get(name) {
                Some(written) => (format!("'{written}'"), format!("'{written} {op} null'")),
                None => ("this value".to_string(), "comparing it with null".to_string()),
            },
        };
        if matches!(subject_ty, Some(Ty::Absent)) {
            let always = if eq { "always true" } else { "always false" };
            typing.report_with(codes::PRESENCE_TEST_CONSTANT, format!("{named} is always null here, so {test} is {always} — nothing on this path gives it a value."), Severity::Info);
            continue;
        }
        let absent = match subject_ty {
            Some(ty) => Some(may_be_absent(ty)),
            None => typing.name_may_be_absent(bare_name(subject).unwrap_or("")),
        };
        if absent != Some(false) || refused_as_read_through_absent(typing, subject) {
            continue;
        }
        let always = if eq { "always false" } else { "always true" };
        typing.report_with(codes::PRESENCE_TEST_CONSTANT, format!("{named} always has a value here, so {test} is {always} — nothing on this path can make it absent."), Severity::Info);
    }
}

// ── A list that is never absent ──

/// `MOV_LIST_NEVER_ABSENT`'s message: the list as written, where the slot
/// it stands in shows it (`written`), else "This value", and the test that
/// asks what was meant, as a call over the list as written, else in words.
pub fn never_absent_message(asked: NeverAbsentAsk, written: Option<&str>, every_list: bool) -> String {
    let subject = written.map_or_else(|| "This value".to_string(), |written| format!("'{written}'"));
    // A value that is a list on one arm only: no count of it checks, so the
    // test is said of the list it may be.
    let written = written.filter(|_| every_list);
    // A name in backticks is quoted in double ones, as Markdown spells it.
    let code = |text: String| if text.contains('`') { format!("`` {text} ``") } else { format!("`{text}`") };
    let count = |op: &str, words: &str| written.map_or_else(|| format!("whether its count is {words}"), |written| code(format!("count({written}) {op}")));
    let (said, remedy) = match asked {
        NeverAbsentAsk::Fallback => ("the fallback after it is never taken", format!("To act on an empty list, test {}", count("== 0", "0"))),
        NeverAbsentAsk::NullTest { always_true: false } => ("testing it for null is always false", format!("To ask whether it is empty, test {}", count("== 0", "0"))),
        NeverAbsentAsk::NullTest { always_true: true } => ("testing it for null is always true", format!("To ask whether it holds anything, test {}", count("> 0", "more than 0"))),
        NeverAbsentAsk::Condition => ("as a condition it is always true", format!("To ask whether it holds anything, test {}", count("> 0", "more than 0"))),
    };
    let (is, remedy) = if every_list {
        ("is a list, and a list is never absent (an empty list is not absent)", remedy)
    } else {
        ("is never absent, and it may be a list (an empty list is not absent)", format!("{remedy} where it is a list"))
    };
    format!("{subject} {is}, so {said}. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. {remedy}.")
}

/// `MOV_LIST_NEVER_ABSENT` for `subject`, its message in words until the
/// slot it stands in prints it as written (`place_never_absent`).
pub fn never_absent_diagnostic((subject, ty): (&Expression, &Ty), asked: NeverAbsentAsk, span: Span) -> Diagnostic {
    let every_list = is_list_never_absent(ty);
    let mut diagnostic = Diagnostic::error(codes::LIST_NEVER_ABSENT, never_absent_message(asked, None, every_list), span);
    diagnostic.never_absent = Some(NeverAbsent { subject: subject.clone(), asked, every_list });
    diagnostic
}

/// A fallback after a list that is never absent (`coalesce(xs, y)`,
/// `xs ?? y`): it can never be taken. True when it was refused, for the call
/// to answer no type: what follows from a value already refused says nothing.
pub fn refuse_dead_fallback(typing: &mut Typing, args: &[Expression], types: &[Option<Ty>]) -> bool {
    let Some(last) = args.len().checked_sub(1) else { return false };
    // The first such list makes every argument after it unreachable: one fault.
    for (arg, ty) in args[..last].iter().zip(types) {
        let Some(ty) = ty.as_ref().filter(|ty| may_be_list_never_absent(ty)) else { continue };
        typing.diagnostics.push(never_absent_diagnostic((arg, ty), NeverAbsentAsk::Fallback, typing.span));
        return true;
    }
    false
}

/// A choice whose arms are a list and `null` itself (`c ? xs : null`, a
/// body that returns a list and `null`): a list that may be absent, a type
/// no program can declare, whose null test says nothing once the list is
/// empty. The empty list is the list of none.
pub fn chooses_list_or_null(arms: &[Option<&Ty>]) -> bool {
    arms.iter().flatten().any(|arm| is_list_never_absent(arm)) && arms.iter().flatten().any(|arm| matches!(arm, Ty::Absent))
}

/// A conditional choosing between a list and `null` (`chooses_list_or_null`).
/// True when it was refused, for the choice to answer no type: what follows
/// from a value already refused says nothing.
pub fn refuse_list_or_null_choice(typing: &mut Typing, arms: &[Option<&Ty>]) -> bool {
    if !chooses_list_or_null(arms) {
        return false;
    }
    typing.report(codes::LIST_NEVER_ABSENT, "This chooses between a list and null, and a list is never absent: an empty list is the absent list. Answer [] for none in place of null.");
    true
}

/// A null test on a list that is never absent: `always_true` for `!= null`
/// and for `exists`, which are true for every list.
fn report_list_null_test(typing: &mut Typing, subject: (&Expression, &Ty), always_true: bool) {
    typing.diagnostics.push(never_absent_diagnostic(subject, NeverAbsentAsk::NullTest { always_true }, typing.span));
}

/// A list that is never absent where a condition stands (`if (xs)`, `xs ?
/// a : b`, `!xs`, an operand of `||` or `&&`, a walk's WHERE): always true,
/// even empty. True when it was refused.
pub fn refuse_list_condition(typing: &mut Typing, condition: &Expression, ty: Option<&Ty>) -> bool {
    match list_condition_refusal(condition, ty, typing.span) {
        Some(diagnostic) => {
            typing.diagnostics.push(diagnostic);
            true
        }
        None => false,
    }
}

/// `refuse_list_condition`'s diagnostic, for a place that reports without a
/// `Typing`.
pub fn list_condition_refusal(condition: &Expression, ty: Option<&Ty>, span: Span) -> Option<Diagnostic> {
    let ty = ty.filter(|ty| is_list_never_absent(ty))?;
    Some(never_absent_diagnostic((condition, ty), NeverAbsentAsk::Condition, span))
}

/// The span of the removal of `ai(…)` (`AI_REMOVED`), raised at the slot
/// while typing, narrowed to the call where the slot holds exactly one call
/// that lowers to one (found by its kind in the lowered tree) and the slot
/// raised exactly one removal.
pub fn place_ai_removed(slot: &ExprSlot, diagnostics: &mut [Diagnostic]) {
    let mut removed = diagnostics.iter_mut().filter(|d| d.code == codes::V5_SPELLING && d.message == AI_REMOVED);
    let (Some(diagnostic), None) = (removed.next(), removed.next()) else { return };
    let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
    fn calls<'t>(e: &'t MExpr, raw: &str, into: &mut Vec<&'t MExpr>) {
        if matches!(e, MExpr::Call { .. }) && matches!(movement_parser::lowering::lower_expression(e, raw), Ok(Expression::Llm { .. })) {
            into.push(e);
        }
        for child in crate::families::calls::expression_children(e) {
            calls(child, raw, into);
        }
    }
    let mut found = Vec::new();
    calls(&tree, &slot.raw, &mut found);
    if let [call] = found.as_slice() {
        diagnostic.span = crate::families::calls::span_of_extent(slot, call.at());
    }
}

/// Each `MOV_LIST_NEVER_ABSENT` raised in `slot` names its list as the slot
/// writes it, and prints its test over that text: where the list's lowered
/// form is written exactly as often in the slot as it was refused (the
/// diagnostics do not say which occurrence they are about). Elsewhere (a
/// WHERE's alias read, which lowers otherwise alone) the message stays in
/// words.
pub fn place_never_absent(slot: &ExprSlot, diagnostics: &mut [Diagnostic]) {
    if !diagnostics.iter().any(|d| d.never_absent.is_some()) {
        return;
    }
    let marks: Vec<Option<(serde_json::Value, NeverAbsentAsk, bool)>> =
        diagnostics.iter_mut().map(|d| d.never_absent.take().map(|m| (crate::families::value_itself::plain(&m.subject), m.asked, m.every_list))).collect();
    let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
    let src = movement_parser::util::utf16::Utf16::new(&slot.raw);
    let wanted: Vec<&serde_json::Value> = marks.iter().flatten().map(|(subject, _, _)| subject).collect();
    let mut found: Vec<(serde_json::Value, String)> = Vec::new();
    outermost_written(&tree, (&slot.raw, &src), &wanted, &mut found);
    for (diagnostic, mark) in diagnostics.iter_mut().zip(&marks) {
        let Some((subject, asked, every_list)) = mark else { continue };
        let written: Vec<&String> = found.iter().filter(|(lowered, _)| lowered == subject).map(|(_, text)| text).collect();
        // One text, however often it stands, so whichever was refused is it.
        let Some(first) = written.first() else { continue };
        if written.iter().any(|text| text != first) {
            continue;
        }
        if first.contains('\n') {
            continue;
        }
        diagnostic.message = never_absent_message(*asked, Some(first), *every_list);
    }
}

/// Each sub-expression of `e`, outermost first, whose lowering is one of
/// `wanted`, with its text as written; what it holds is not searched.
fn outermost_written(e: &MExpr, (raw, src): (&str, &movement_parser::util::utf16::Utf16), wanted: &[&serde_json::Value], into: &mut Vec<(serde_json::Value, String)>) {
    if let Ok(lowered) = movement_parser::lowering::lower_expression(e, raw) {
        let lowered = crate::families::value_itself::plain(&lowered);
        if wanted.contains(&&lowered) {
            let at = e.at();
            into.push((lowered, src.text(at.start, at.end)));
            return;
        }
    }
    for child in crate::families::calls::expression_children(e) {
        outermost_written(child, (raw, src), wanted, into);
    }
}

/// A field read here refused for reading through a value that may be absent
/// (`only(…).Text != null`, `c.Text != null` with `c = only(…)`). The read is
/// typed by the field once its record is there, so the field alone looks
/// always present; but the test's subject is absent whenever the record is,
/// so calling the test constant would be wrong, and the refusal already says
/// what to write.
fn refused_as_read_through_absent(typing: &Typing, subject: &Expression) -> bool {
    let Some((root, property)) = direct_field_read(subject) else { return false };
    let root = quote_name(&root);
    typing.diagnostics.iter().any(|d| {
        d.code == codes::ABSENT_REQUIRED
            && d.span == typing.span
            && d.read_through.as_ref().is_some_and(|(through, field)| *through == root && *field == property)
    })
}

/// `subjectLabel`: a presence test's subject as the author spelled it.
fn subject_label(expr: &Expression) -> Option<String> {
    if let Some(name) = bare_name(expr) {
        return Some(name.to_string());
    }
    direct_field_read(expr).map(|(root, property)| format!("{root}.{}", quote_name(&property)))
}

/// `reportConstantPresenceTest`.
fn report_constant_presence_test(typing: &mut Typing, name: &str, test: &str, verdict: &str) {
    if typing.name_may_be_absent(name) != Some(false) {
        return;
    }
    typing.report_with(
        codes::PRESENCE_TEST_CONSTANT,
        format!("'{name}' always has a value here, so '{test}' is {verdict} — nothing on this path can make it absent."),
        Severity::Info,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceAsk {
    Present,
    Absent,
}

/// `refuseTextPresenceTest`: an extracted text is never absent, whether the
/// keyword's result or a record the call (`extract` / `extractOne`) hands
/// back. True when it fired.
fn refuse_text_presence_test(typing: &mut Typing, subject: &Expression, asks: PresenceAsk) -> bool {
    let Some((root, property)) = direct_field_read(subject) else { return false };
    // The call's record as a walk starts from it: one that may not be there
    // (`extractOne`'s, unguarded) reads `text | absent`, and testing that for
    // null says something.
    match typing.walk_start(&root) {
        Some(Position::Local(local)) if local.extracted.is_some() => {
            if !matches!(local.reads.get(&property), Some(Some(Ty::Text))) {
                return false;
            }
        }
        Some(Position::Extract { node, .. }) => {
            let Some(declared) = node.properties.get(&property) else { return false };
            if !declared.reads_as_present_text {
                return false;
            }
        }
        _ => return false,
    }
    let label = format!("{root}.{}", quote_name(&property));
    let (verdict, fix) = match asks {
        PresenceAsk::Present => ("always true", format!("`{label} != \"\"` (or `LENGTH({label}) > 0`)")),
        PresenceAsk::Absent => ("always false", format!("`{label} == \"\"`")),
    };
    let remedy = format!("Annotate it `<text | null>` to keep the null test, or test whether it is empty instead: {fix}");
    typing.report(
        codes::PRESENCE_TEST_ON_TEXT,
        format!("'{label}' is extracted text, and a text the model did not find is \"\" — never absent — so testing it for null is {verdict}. {remedy}."),
    );
    true
}

// ── Enums ──

/// What an enum rule reports: a code, a message, and a severity when it is no error.
pub struct EnumDiagnostic {
    pub code: &'static str,
    pub message: String,
    pub severity: Option<Severity>,
}

fn report_enum(typing: &mut Typing, found: EnumDiagnostic) {
    match found.severity {
        Some(severity) => typing.report_with(found.code, found.message, severity),
        None => typing.report(found.code, found.message),
    }
}

/// `checkEnumDomain`: a closed enum with no options accepts nothing.
pub fn check_enum_domain(enum_ty: &Ty, subject: &str) -> Option<EnumDiagnostic> {
    let Ty::Enum { options, open } = enum_ty else { return None };
    if open.is_some() || !options.is_empty() {
        return None;
    }
    Some(EnumDiagnostic {
        code: codes::ENUM_EMPTY_DOMAIN,
        message: format!(
            "{subject} has no values to choose from — the connected system currently offers none, so its option set is empty. No value can satisfy it, which makes this impossible rather than mistaken: it is not a typo, and no spelling would work. Nothing can use this field until an option exists."
        ),
        severity: None,
    })
}

/// `checkEnumLiteral`: a text literal where an enum's value goes is one of its options.
pub fn check_enum_literal(literal: &str, enum_ty: &Ty) -> Option<EnumDiagnostic> {
    if let Some(empty) = check_enum_domain(enum_ty, "This field") {
        return Some(empty);
    }
    let Ty::Enum { options, open } = enum_ty else { return None };
    if options.iter().any(|o| o == literal) {
        return None;
    }
    let did_you_mean = |closest: Option<&str>| closest.map_or(String::new(), |c| format!(" Did you mean {}?", string_literal(c)));
    if let Some(open) = open {
        if let Some(pattern) = &open.allow_pattern {
            match pattern_matches(pattern, literal) {
                Some(true) => return None,
                Some(false) => {}
                None => return None,
            }
        }
        let closest = closest_by_edit_distance(literal, options);
        let known: Vec<&str> = options.iter().take(20).map(String::as_str).collect();
        return Some(EnumDiagnostic {
            code: codes::VALUE_UNLISTED,
            message: format!(
                "{} isn't among the known values here (the list may be incomplete) — known: {}.{}",
                string_literal(literal),
                known.join(" | "),
                did_you_mean(closest)
            ),
            severity: Some(Severity::Warning),
        });
    }
    let closest = closest_by_edit_distance(literal, options);
    Some(EnumDiagnostic {
        code: codes::ENUM_UNKNOWN_VALUE,
        message: format!(
            "{} isn't a value of {} — expected one of: {}.{}",
            string_literal(literal),
            spell_type(enum_ty),
            options.join(" | "),
            did_you_mean(closest)
        ),
        severity: None,
    })
}

/// `checkAddressPins`: each value an event address pins is one its hop
/// offers — the `action` pin against the event node's own enum, then the hop
/// pins in the order the adapter keys them, each against the options
/// published under the pins before it. A pin nobody can vouch for ends the
/// walk; an error ends it too.
pub fn address_pin_diagnostics(schema: &movement_parser::catalog::types::InstanceSchema, address: &crate::types::event_address::EventAddress) -> Vec<EnumDiagnostic> {
    let pin = |key: &str| address.narrowing.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let mut found = Vec::new();
    let action_type = schema.positions.get(&address.event).and_then(|p| p.properties.get("action")).map(Ty::from_schema);
    if let (Some(action), Some(action_type @ Ty::Enum { .. })) = (pin("action"), action_type)
        && let Some(diagnostic) = check_enum_literal(&action, &action_type)
    {
        let is_error = diagnostic.severity.is_none();
        found.push(diagnostic);
        if is_error {
            return found;
        }
    }
    found
}

/// What the removed `ai(…)` call is refused with: why, and what is written
/// in its place.
pub const AI_REMOVED: &str = "`ai(…)` is removed: its model saw only the prompt's text. Where data is fed in, declare a node whose described field is what is wanted and read it with `extractOne([…], Node)?.Field`; where none is, write the text itself. A required field takes the read with a fallback: `?? \"…\"`.";

// ── Dicts ──

/// A literal key a dict written as a literal does not have (`reportUnknownDictKey`).
pub fn unknown_dict_key(typing: &mut Typing, key: &str, keys: &[String]) {
    let closest = closest_by_edit_distance(key, keys);
    let written = if keys.is_empty() { "no keys at all".to_string() } else { keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ") };
    typing.report(
        codes::DICT_UNKNOWN_KEY,
        format!(
            "this dict has no key \"{key}\" — it was written with: {written}.{}",
            closest.map_or(String::new(), |c| format!(" Did you mean \"{c}\"?"))
        ),
    );
}

/// `requireDictKey`: a dict is keyed by text.
pub fn require_dict_key(typing: &mut Typing, ty: Option<&Ty>, where_: &str) {
    let Some(ty) = ty.map(crate::types::field::unbranded) else { return };
    let key = strip_absent(&ty);
    match key {
        Ty::Text | Ty::Owned(_) | Ty::Enum { .. } => return,
        Ty::Union(members) if members.iter().all(|m| matches!(m, Ty::Text | Ty::Owned(_) | Ty::Enum { .. })) => return,
        _ => {}
    }
    let repair = if matches!(key, Ty::Date | Ty::Datetime) {
        "write the spelling down — `DATE.FORMAT(d, \"YYYY-MM-DD\")`"
    } else {
        "write it into text — `\"${…}\"`"
    };
    let described = spell_type(key);
    typing.report(
        codes::DICT_KEY_NOT_TEXT,
        format!("a dict is keyed by text, and this key is {described} ({where_}). There is no one way to spell {described} as text, so {repair}."),
    );
}

// ── Spreads ──

/// `spreadParts`, the judging half: what `...x` splices into a list must be
/// there and must be several things.
pub fn list_spread(typing: &mut Typing, spread: &Ty) {
    if is_maybe_absent(Some(spread)) {
        typing.report(
            codes::ABSENT_REQUIRED,
            format!(
                "'...' splices a list's members into this list, and what it spreads may be absent ({}, or nothing) — guard it, or spread a list that is always there ('...(xs ?? [])').",
                spell_type(strip_absent(spread))
            ),
        );
    }
    let present = strip_absent(spread);
    match present {
        Ty::Tuple { .. } | Ty::List { .. } => {}
        Ty::Union(_) => {
            if collection_element_of(present).is_none() {
                typing.report(
                    codes::LIST_SPREAD_NOT_A_LIST,
                    format!(
                        "'...' splices a list's members into this list, and this is {} — which may be one thing, not several. Spread a list ('[a, ...xs]').",
                        spell_type(present)
                    ),
                );
            }
        }
        _ => typing.report(
            codes::LIST_SPREAD_NOT_A_LIST,
            format!(
                "'...' splices a list's members into this list, and this is {} — one thing, not several. Write it as a member ('[a, x]') rather than spreading it, or spread a list ('[a, ...xs]').",
                spell_type(present)
            ),
        ),
    }
}

/// `spreadKeys`, the refusal: what `...x` copies into a map has no keys in hand.
pub fn map_spread_not_keyed(typing: &mut Typing, present: &Ty) {
    let message = if matches!(present, Ty::Record(_)) {
        "'...' copies a record's fields into this map, and this record's fields are read from its system one at a time — the program doesn't hold them. Write the fields you want ('{ name: r.name, … }')".to_string()
    } else {
        format!(
            "'...' copies a map's keys (or a record's fields) into this map, and this is {} — it has no keys. Write it under a key ('{{ k: x }}'), or spread a map or a record",
            spell_type(present)
        )
    };
    typing.report(codes::MAP_SPREAD_NOT_KEYED, message);
}

/// `{ k: v, ...m }` where `m` always has `k`.
pub fn map_key_overwritten(typing: &mut Typing, key: &str) {
    typing.report(
        codes::MAP_KEY_OVERWRITTEN,
        format!("'{key}' is written before a spread that always has '{key}', so the spread overwrites it — move '{key}: …' after the spread to override it, or drop it"),
    );
}

// ── Order ──

#[derive(Clone, Copy)]
enum Fold {
    At,
    Aggregate(AggregationFunction),
}

/// `checkFoldOrder`: an order-sensitive fold over a collection whose order means nothing.
fn check_fold_order(typing: &mut Typing, fold: Fold, argument: &Expression, position: Option<&Position>) {
    // An index read is no call a program writes: named by its form.
    let (spelling, which) = match fold {
        Fold::At => ("Reading `xs[i]`", "at"),
        Fold::Aggregate(AggregationFunction::First) => ("FIRST", "first"),
        Fold::Aggregate(AggregationFunction::Last) => ("LAST", "last"),
        Fold::Aggregate(AggregationFunction::Join) => ("JOIN", "join"),
        Fold::Aggregate(_) => return,
    };
    let (order, subject) = collection_ordering(typing, argument, position);
    if order != CollectionOrder::Unordered {
        return;
    }
    let named = subject.as_ref().map_or("this collection".to_string(), |s| format!("'{s}'"));
    let order_by_fix = match &subject {
        Some(subject) if matches!(argument, Expression::Traverse { steps, .. } if !steps.is_empty()) => format!(
            " Order the hop (`-[:{subject} ORDER BY `…` DESC]->`), or reach for a relationship the source keeps in order."
        ),
        _ => " Order the traversal it came from, or reach for a relationship the source keeps in order.".to_string(),
    };
    let meaning = match which {
        "join" => format!("{spelling} writes the values out in the order they come in, and {named} comes back in no particular order — the same line would read differently run to run."),
        "at" => format!("{spelling} reads a position in a sequence, and {named} comes back in no particular order — every index picks an arbitrary member."),
        _ => {
            let end = if which == "last" { "last" } else { "first" };
            format!("{spelling} takes the {end} of a sequence, and {named} comes back in no particular order — so there is no {end}.")
        }
    };
    let only_fix = if matches!(which, "first" | "last") {
        " If you mean the one that matched, write ONLY(…) — it answers that one and fails the run if there turns out to be more than one. To take the best of several, sort in the walk with ORDER BY … DESC and LIMIT 1."
    } else {
        ""
    };
    typing.report(codes::FOLD_NEEDS_ORDER, format!("{meaning}{only_fix}{order_by_fix}"));
}

/// `collectionOrdering`: the order a collection comes back in, and what to call it.
pub fn collection_ordering(typing: &Typing, expr: &Expression, position: Option<&Position>) -> (CollectionOrder, Option<String>) {
    match expr {
        // A field read off a name: the order its type carries (`lair.Title`,
        // `lair` a walk's records).
        Expression::Traverse { alias_root, steps, .. } if steps.is_empty() => {
            (collection_order_of(typing.read_type_of(expr).and_then(Option::as_ref)), alias_root.clone().filter(|n| !crate::families::calls::is_nested_call_name(n)))
        }
        // One record, or none: nothing to order.
        Expression::Traverse { .. } if typing.walk_holds_of(expr).is_some_and(|holds| holds != crate::types::field::WalkHolds::Many) => (CollectionOrder::Unknown, None),
        Expression::Traverse { .. } => match typing.walk_ordering_of(expr) {
            Some((order, edge)) => (*order, edge.clone()),
            None => (CollectionOrder::Unknown, None),
        },
        // Written members keep their order; a spread keeps the one it splices in.
        Expression::List { elements } => elements
            .iter()
            .filter_map(|e| match e {
                ListElement::Spread(s) => Some(collection_ordering(typing, &s.expression, position)),
                ListElement::Expression(_) => None,
            })
            .find(|(order, _)| *order == CollectionOrder::Unordered)
            .unwrap_or((CollectionOrder::Ordered, None)),
        Expression::Aggregate { fn_: AggregationFunction::Sort, .. } => (CollectionOrder::Ordered, None),
        Expression::Function { fn_, .. } if movement_parser::surface::table::is_typed_sort(fn_) => (CollectionOrder::Ordered, None),
        Expression::Aggregate { fn_: AggregationFunction::Collect, expression, .. } => collection_ordering(typing, expression, position),
        // A dict holds its keys as a set; a list's repeats removed keep its order.
        Expression::Function { fn_, .. } if fn_.starts_with("dict.") => (CollectionOrder::Unordered, None),
        // Members chosen at random have no first one.
        Expression::Function { fn_, .. } if fn_ == "list.sample" => (CollectionOrder::Unordered, None),
        Expression::Function { fn_, args } if fn_ == "list.distinct" => match args.first() {
            Some(list) => collection_ordering(typing, list, position),
            None => (CollectionOrder::Unknown, None),
        },
        // A list built from lists keeps their order, or has none where one has none.
        Expression::Function { fn_, args } if crate::types::list_functions::answer_order_of(fn_).is_some() => {
            let given: Vec<_> = crate::types::list_functions::answer_order_of(fn_).unwrap_or_default().iter().filter_map(|i| args.get(*i)).map(|a| collection_ordering(typing, a, position)).collect();
            match given.iter().find(|(order, _)| *order == CollectionOrder::Unordered) {
                Some(unordered) => unordered.clone(),
                None if given.iter().all(|(order, _)| *order == CollectionOrder::Ordered) => (CollectionOrder::Ordered, None),
                None => (CollectionOrder::Unknown, None),
            }
        }
        Expression::Property { property_type_id: name, .. } | Expression::EdgeProperty { property_type_id: name, .. } | Expression::AliasRef { name } => {
            // A block that answers records holds them on the name, with the
            // order of the walk it ran over (`ns = c-[p:People]-> { return p }`).
            let ty = position.and_then(|p| lookup_property_type(Some(p), name)).or_else(|| typing.bare_name_type(name));
            // A call written in place is read through a name nobody wrote.
            (collection_order_of(ty.as_ref()), Some(name.clone()).filter(|n| !crate::families::calls::is_nested_call_name(n)))
        }
        _ => (CollectionOrder::Unknown, None),
    }
}

/// `checkOrderingKey`: one value per element, read from the element alone.
pub fn ordering_key(typing: &mut Typing, key: &Expression, key_ty: Option<&Ty>, site: &str) {
    if let Some(call) = impure_key_call(key) {
        typing.report(
            codes::ORDER_KEY_IMPURE,
            format!("{site} reads this key once per record and compares the answers, so it has to be a function of the record — {call} isn't. Read a field, or a short path to one."),
        );
        return;
    }
    if key_ty.is_some_and(|t| collection_element_of(t).is_some()) {
        typing.report(
            codes::ORDER_KEY_MULTI,
            format!("{site} needs one value per record to rank it by, and this key answers with several. Fold it to one (NUMBER.SMALLEST(…), NUMBER.LARGEST(…), FIRST(…)), or key on a single-valued field."),
        );
    }
}

/// `impureKeyCall`: the call inside a key that is no function of the element.
fn impure_key_call(expr: &Expression) -> Option<&'static str> {
    match expr {
        // The removed `ai(…)` is refused by its own rule, once.
        Expression::ExtractValue { .. } => Some("EXTRACT_VALUE(…)"),
        Expression::KgExists { .. } => Some("KG_EXISTS(…)"),
        Expression::KgValue { .. } => Some("KG_VALUE(…)"),
        other => sub_expressions(other).into_iter().find_map(impure_key_call),
    }
}

/// `subExpressions`: every expression written inside one.
pub fn sub_expressions(expr: &Expression) -> Vec<&Expression> {
    use movement_parser::lowering::expression::{ListElement, ObjectMember, TraversalStep};
    match expr {
        Expression::Traverse { steps, expression, .. } => {
            let mut out = vec![&**expression];
            out.extend(steps.iter().filter_map(|s| match s {
                TraversalStep::Edge(edge) => edge.expression_filter.as_deref(),
                _ => None,
            }));
            out
        }
        Expression::ResourceTraverse { expression_filter, expression, .. } => match expression_filter {
            Some(filter) => vec![&**filter, &**expression],
            None => vec![&**expression],
        },
        Expression::Aggregate { expression, order_by, .. } => match order_by {
            Some(key) => vec![&**expression, &**key],
            None => vec![&**expression],
        },
        Expression::Not { expression } | Expression::Negate { expression } | Expression::Field { expression, .. } => vec![&**expression],
        Expression::At { expression, index } => vec![&**expression, &**index],
        Expression::Arithmetic { left, right, .. } | Expression::Compare { left, right, .. } => vec![&**left, &**right],
        Expression::Logical { operands, .. } => operands.iter().collect(),
        Expression::Concat { parts } => parts.iter().collect(),
        Expression::Conditional { condition, then, else_ } => vec![&**condition, &**then, &**else_],
        Expression::Function { args, .. } => args.iter().collect(),
        Expression::Exists { where_, .. } => where_.as_deref().into_iter().collect(),
        Expression::List { elements } => elements
            .iter()
            .map(|e| match e {
                ListElement::Expression(e) => e,
                ListElement::Spread(s) => &s.expression,
            })
            .collect(),
        Expression::Object { entries } => entries
            .iter()
            .map(|e| match e {
                ObjectMember::Entry { value, .. } => value,
                ObjectMember::Spread(s) => &s.expression,
            })
            .collect(),
        _ => Vec::new(),
    }
}


/// `isBareWalk`: a walk read for its landings.
pub fn is_bare_walk(expr: &Expression) -> bool {
    matches!(expr, Expression::Traverse { steps, expression, .. }
        if !steps.is_empty() && matches!(&**expression, Expression::Property { property_type_id, .. } if property_type_id == POSITION_SENTINEL))
}

/// `isKeyedValue`: a value read by name — a dict, a record.
pub fn is_keyed_value(ty: &Ty) -> bool {
    match strip_absent(ty) {
        Ty::Dict { .. } | Ty::Record(_) => true,
        Ty::Union(members) => members.iter().all(is_keyed_value),
        _ => false,
    }
}

/// `isPlainValue`: no fields to key on, an order of its own.
pub fn is_plain_value(ty: &Ty) -> bool {
    match strip_absent(ty) {
        Ty::Branded { of, .. } => is_plain_value(of),
        Ty::Text | Ty::Owned(_) | Ty::Number | Ty::Boolean | Ty::Date | Ty::Datetime | Ty::Enum { .. } => true,
        Ty::Union(members) => members.iter().all(is_plain_value),
        _ => false,
    }
}

// ── Spelling ──

/// `quoteName`: a name as source text, backticked (and escaped) when it is not bare.
pub fn quote_name(name: &str) -> String {
    let mut chars = name.chars();
    let bare = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if bare {
        return name.to_string();
    }
    let escaped: String = name.chars().flat_map(|c| if c == '\\' || c == '`' { vec!['\\', c] } else { vec![c] }).collect();
    format!("`{escaped}`")
}

/// `closestByEditDistance`: the did-you-mean, measured in UTF-16 units as
/// JavaScript measures a string.
pub fn closest_by_edit_distance<'a>(value: &str, candidates: &'a [String]) -> Option<&'a str> {
    let units: Vec<u16> = value.encode_utf16().collect();
    let mut best: Option<(&str, usize, usize)> = None;
    for candidate in candidates {
        let other: Vec<u16> = candidate.encode_utf16().collect();
        let distance = edit_distance(&units, &other);
        if best.is_none_or(|(_, d, _)| distance < d) {
            best = Some((candidate, distance, other.len()));
        }
    }
    let (best, distance, best_len) = best?;
    let threshold = 2.max(units.len().max(best_len) / 3);
    if distance <= threshold || value.contains(best) || best.contains(value) {
        return Some(best);
    }
    None
}

fn edit_distance(a: &[u16], b: &[u16]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        curr[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev.clone_from(&curr);
    }
    prev[b.len()]
}

// ── Allow patterns ──

/// One element of an id pattern, and how often it repeats.
struct Atom {
    kind: AtomKind,
    min: usize,
    max: usize,
}

enum AtomKind {
    /// A set of characters (`any`: every character but a line break).
    Set { chars: Vec<(char, char)>, negated: bool, any: bool },
    /// `( … )`, matched as a whole.
    Group(Vec<Atom>),
}

/// `new RegExp(pattern).test(text)` for the patterns an adapter writes for
/// id-shaped values: anchors, literals, `.`, character classes with ranges,
/// groups without alternation, and the quantifiers `? * + {n} {n,} {n,m}`.
/// `None` for anything beyond that, which the TypeScript's unparseable
/// pattern also answers with silence.
fn pattern_matches(pattern: &str, text: &str) -> Option<bool> {
    let p: Vec<char> = pattern.chars().collect();
    let (mut i, mut anchored_start, mut anchored_end) = (0, false, false);
    if p.first() == Some(&'^') {
        anchored_start = true;
        i = 1;
    }
    let mut end = p.len();
    if end > i && p[end - 1] == '$' && (end < 2 || p[end - 2] != '\\') {
        anchored_end = true;
        end -= 1;
    }
    let atoms = parse_atoms(&p, &mut i, end, false)?;
    if i != end {
        return None;
    }
    let t: Vec<char> = text.chars().collect();
    let starts: Vec<usize> = if anchored_start { vec![0] } else { (0..=t.len()).collect() };
    Some(starts.into_iter().any(|start| match_sequence(&atoms, &t, start, &|at| !anchored_end || at == t.len())))
}

/// The atoms of `p` from `i` up to `end`, or up to the `)` that closes a
/// group when `in_group`.
fn parse_atoms(p: &[char], i: &mut usize, end: usize, in_group: bool) -> Option<Vec<Atom>> {
    let mut atoms: Vec<Atom> = Vec::new();
    while *i < end {
        let kind = match p[*i] {
            '[' => {
                let mut j = *i + 1;
                let negated = p.get(j) == Some(&'^');
                if negated {
                    j += 1;
                }
                let mut chars = Vec::new();
                while j < end && p[j] != ']' {
                    let mut c = p[j];
                    if c == '\\' {
                        j += 1;
                        c = *p.get(j)?;
                        if c.is_ascii_alphanumeric() {
                            return None;
                        }
                    }
                    if p.get(j + 1) == Some(&'-') && p.get(j + 2).is_some_and(|n| *n != ']') {
                        chars.push((c, p[j + 2]));
                        j += 3;
                    } else {
                        chars.push((c, c));
                        j += 1;
                    }
                }
                if j >= end {
                    return None;
                }
                *i = j + 1;
                AtomKind::Set { chars, negated, any: false }
            }
            '.' => {
                *i += 1;
                AtomKind::Set { chars: Vec::new(), negated: false, any: true }
            }
            '\\' => {
                let c = *p.get(*i + 1)?;
                if c.is_ascii_alphanumeric() {
                    return None;
                }
                *i += 2;
                AtomKind::Set { chars: vec![(c, c)], negated: false, any: false }
            }
            '(' => {
                // `(?:`, `(?=` and the like are beyond this reading.
                if p.get(*i + 1) == Some(&'?') {
                    return None;
                }
                *i += 1;
                let inner = parse_atoms(p, i, end, true)?;
                if p.get(*i) != Some(&')') || *i >= end {
                    return None;
                }
                *i += 1;
                AtomKind::Group(inner)
            }
            ')' if in_group => return Some(atoms),
            ')' | '|' | '*' | '+' | '?' | '{' | '^' | '$' => return None,
            c => {
                *i += 1;
                AtomKind::Set { chars: vec![(c, c)], negated: false, any: false }
            }
        };
        let (min, max) = match p.get(*i).filter(|_| *i < end) {
            Some('?') => (0, 1),
            Some('*') => (0, usize::MAX),
            Some('+') => (1, usize::MAX),
            Some('{') => {
                let close = (*i..end).find(|k| p[*k] == '}')?;
                let inner: String = p[*i + 1..close].iter().collect();
                let bounds = match inner.split_once(',') {
                    None => {
                        let n = inner.parse().ok()?;
                        (n, n)
                    }
                    Some((lo, "")) => (lo.parse().ok()?, usize::MAX),
                    Some((lo, hi)) => (lo.parse().ok()?, hi.parse().ok()?),
                };
                *i = close;
                bounds
            }
            _ => {
                atoms.push(Atom { kind, min: 1, max: 1 });
                continue;
            }
        };
        *i += 1;
        atoms.push(Atom { kind, min, max });
    }
    (!in_group).then_some(atoms)
}

/// Whether `atoms` match `t` from `at` with `then` accepting where they end,
/// each atom taking as many repeats as it can first.
fn match_sequence(atoms: &[Atom], t: &[char], at: usize, then: &dyn Fn(usize) -> bool) -> bool {
    let Some((atom, rest)) = atoms.split_first() else { return then(at) };
    match_repeats(atom, 0, t, at, &|next| match_sequence(rest, t, next, then))
}

fn match_repeats(atom: &Atom, done: usize, t: &[char], at: usize, then: &dyn Fn(usize) -> bool) -> bool {
    // A repeat that consumes nothing only counts toward the minimum, so a
    // group that can match empty cannot repeat for ever.
    let more = done < atom.max && match_once(atom, t, at, &|next| (next != at || done < atom.min) && match_repeats(atom, done + 1, t, next, then));
    more || (done >= atom.min && then(at))
}

fn match_once(atom: &Atom, t: &[char], at: usize, then: &dyn Fn(usize) -> bool) -> bool {
    match &atom.kind {
        AtomKind::Set { chars, negated, any } => {
            let Some(c) = t.get(at) else { return false };
            let accepted = if *any { *c != '\n' } else { chars.iter().any(|(lo, hi)| lo <= c && c <= hi) != *negated };
            accepted && then(at + 1)
        }
        AtomKind::Group(inner) => match_sequence(inner, t, at, then),
    }
}

// ── Event addresses ──

/// `checkAddressPins` for the address `hops` off `instance`, said at
/// `span`: the pins the adapter narrows events by. Its WHERE's choices are
/// the WHERE's typing's to hold, as a walk's are.
pub(crate) fn address_pins(instance: &crate::types::position::InstanceRef, hops: &str, span: movement_parser::ast::Span) -> Vec<crate::diagnostic::Diagnostic> {
    let address = crate::types::event_address::event_address_in(instance, hops);
    let pinned = address.as_ref().map(|address| address_pin_diagnostics(&instance.schema, address)).unwrap_or_default();
    pinned
        .into_iter()
        .map(|found| crate::diagnostic::Diagnostic { severity: found.severity, ..crate::diagnostic::Diagnostic::error(found.code, found.message, span) })
        .collect()
}

// ── Required records ──

impl crate::checker::Checker<'_> {
    /// `reportAbsentEdgeEnd`: an end of a link or unlink that may not be
    /// there; only the first such end is reported.
    pub fn report_absent_edge_end(&mut self, verb: &str, from: &str, edge: &str, to: Option<&str>, span: movement_parser::ast::Span, scope: crate::scope::ScopeId) {
        for name in std::iter::once(from).chain(to) {
            let pos = match self.scopes.resolve(scope, name) {
                crate::scope::Resolution::Found(id) => self.scopes.symbol(id).types.pos.clone(),
                _ => None,
            };
            let Some(Position::MaybeEmpty(of)) = pos else { continue };
            self.report(
                codes::ABSENT_REQUIRED,
                format!(
                    "'{name}' is {} that may not be there, so this {verb} can't be guaranteed to happen — and nothing in this statement says it might be skipped. Test it first: '{}'.",
                    crate::types::position::describe_position(&of),
                    self.code(&format!("if {name} != null {{ {verb} {from} -[:{edge}]-> {} }}", to.unwrap_or("…")))
                ),
                span,
            );
            return;
        }
    }
}

/// What a write field's absence rule needs of the write around it: the
/// writes family resolves the target, this family judges the value.
pub struct WriteFieldAbsence<'a> {
    pub field: &'a movement_parser::ast::FieldEntry,
    /// The spread the field was written by (`...v`), when it was.
    pub spread: Option<&'a str>,
    /// The field's declared type on the target (`root.fields[name]`), when known.
    pub target_type: Option<&'a Ty>,
    /// The field's value as its slot typed it.
    pub value_type: Option<&'a Ty>,
    /// `graph.type`, or the target as the write describes it.
    pub root_description: &'a str,
    /// An update, or a field the target does not require on create.
    pub may_leave_unset: bool,
    /// The field is part of the write's `unique by` identity.
    pub identifies: bool,
}

/// `checkWrite`'s require-present rule for one field: a value that may be
/// absent can't fill a plain field (`?:` is its home), unless the field itself
/// may be absent. `None` when the field takes the value.
pub fn write_field_absence(input: WriteFieldAbsence) -> Option<crate::diagnostic::Diagnostic> {
    if matches!(input.value_type, Some(Ty::Absent)) {
        return Some(crate::diagnostic::Diagnostic::error(
            codes::ABSENT_REQUIRED,
            format!(
                "'{}' on {} needs a value, but '{}' is always absent — write a value that is there",
                input.field.name,
                input.root_description,
                input.field.value.raw.trim()
            ),
            input.field.value.span,
        ));
    }
    let value_type = input.value_type.filter(|t| is_maybe_absent(Some(t)))?;
    if matches!(input.field.semantics, Some(movement_parser::ast::FieldWriteMode::Fill)) || is_maybe_absent(input.target_type) {
        return None;
    }
    let field = input.field;
    let span = field.value.span;
    let described = spell_type(value_type);
    if let Some(spread) = input.spread {
        return Some(crate::diagnostic::Diagnostic::error(
            codes::ABSENT_REQUIRED,
            format!(
                "'{}' on {} needs a value, but '...{spread}' writes '{spread}.{}', which may be absent ({described}). Spread it set-if-empty ('?...{spread}'), or write '{}' on its own line with a value that is always there",
                field.name, input.root_description, field.name, field.name
            ),
            span,
        ));
    }
    let raw = field.value.raw.trim();
    let label = crate::families::names::spell_name(&field.name);
    let lead = format!("'{}' on {} needs a value, but '{raw}' may be absent ({described})", field.name, input.root_description);
    if input.identifies {
        return Some(crate::diagnostic::Diagnostic::error(
            codes::ABSENT_REQUIRED,
            format!(
                "{lead}, and it identifies the record, so a fallback would merge every record written without it into one — write only when it is there: put the write inside '{}'",
                spell_code(&format!("if {raw} != null {{ … }}"))
            ),
            span,
        ));
    }
    let unset = input.may_leave_unset.then(|| format!("'{label} ?: {raw}' to leave it unset when absent"));
    let Some(fallback) = fallback_literal(strip_absent(value_type)) else {
        let lead_in = match &unset {
            Some(unset) => format!("Write {unset}, or"),
            None => "Either".to_string(),
        };
        return Some(crate::diagnostic::Diagnostic::error(
            codes::ABSENT_REQUIRED,
            format!("{lead} — it comes from a branch that might not have run, or an answer that might not be there. {lead_in} test it with '==' and write inside that branch, or gate on it first ('r-[x:…]-> {{ write … }}')"),
            span,
        ));
    };
    let coalesced = spell_code(&format!("{} ?? {fallback}", coalesce_operand(raw)));
    let mut diagnostic = crate::diagnostic::Diagnostic::error(
        codes::ABSENT_REQUIRED,
        format!(
            "{lead} — write '{label}: {coalesced}' to fall back to a value that is always there{}",
            unset.map_or(String::new(), |u| format!(", or {u}"))
        ),
        span,
    );
    diagnostic.fix = Some(serde_json::json!({ "edits": [{ "span": span, "text": coalesced }] }));
    Some(diagnostic)
}

/// `raw` as the left side of `??`: parenthesised where it binds looser (a
/// ternary) or may not be mixed with `??` unparenthesised (`||`, `&&`).
fn coalesce_operand(raw: &str) -> String {
    use movement_parser::tree::{BinaryOp, MExpr};
    match movement_parser::expr::parse_expression_raw(raw) {
        Ok(MExpr::If { .. } | MExpr::Binary { op: BinaryOp::Or | BinaryOp::And, .. }) => format!("({raw})"),
        _ => raw.to_string(),
    }
}

/// `fallbackLiteral`: a value of this type that is always there.
pub(crate) fn fallback_literal(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::Text => Some("\"unknown\""),
        Ty::Number => Some("0"),
        Ty::Boolean => Some("false"),
        Ty::List { .. } => Some("[]"),
        _ => None,
    }
}
