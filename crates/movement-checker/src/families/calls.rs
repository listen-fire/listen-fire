//! The calls family: not yet ported. Its codes (PORT.md has where the
//! TypeScript raises each):
//!
//! - MOV_BUILTIN_ARGS
//! - MOV_BUILTIN_ARG_TYPE
//! - MOV_BUILTIN_NOT_RUN
//! - MOV_BUILTIN_UNUSED
//! - MOV_CALL_ARG_DUPLICATE
//! - MOV_CALL_ARG_MISSING
//! - MOV_CALL_ARG_TYPE
//! - MOV_CALL_ARG_UNKNOWN
//! - MOV_CALL_ARITY
//! - MOV_CALL_NESTED
//! - MOV_CALL_NOT_MOVEMENT
//! - MOV_CALL_RETURNS_NOTHING
//! - MOV_EXPR_CLOSURE_POSITION
//! - MOV_EXPR_PARSE
//! - MOV_FUNCTION_UNKNOWN
//! - MOV_NESTED_CALL_SUSPENDS
//! - MOV_PARAM_NEEDS_TYPE
//! - MOV_RECURSIVE_RETURN_TYPE
//! - MOV_RETURN_NOT_A_VALUE
//! - MOV_RETURN_OUTSIDE_BODY
//! - MOV_STDLIB_ARG_INVALID
//! - MOV_STDLIB_ARG_NOT_LITERAL
//! - MOV_TYPE_TOO_LARGE (raised by `within_type_limit`, binding_types.rs)

use movement_parser::ast::{FireStatement, RValue, MovementDeclaration, ArmExpression, CallArg, CallStatement, CollectionOp, CollectionOpExpression, ExprSlot, Loc, MembersExpression, Span};
use movement_parser::lowering::HeldAsData;
use movement_parser::lowering::expression::{Expression, StaticValue};

use movement_parser::tree::{At, BinaryOp, MExpr, MapMember, StringPart};

use std::collections::HashMap;
use std::rc::Rc;

use crate::checker::Checker;
use crate::families::flow::EffectRow;
use crate::codes;
use crate::scope::{Resolution, ScopeId, Symbol, SymbolId, SymbolKind};
use crate::slots::SlotError;
use crate::types::field::{spell_type, strip_absent};
use crate::types::stdlib::{Builtin, ParamType, STANDARD_LIBRARY, describe_param_type, param_accepts, reads_as_value, stdlib_function_by_id};

/// `describeBuiltin`: the built-in's signature as the author reads it.
pub fn describe_builtin(builtin: &Builtin) -> String {
    builtin.describe()
}

/// A built-in's `form`: how a call of it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinForm {
    Value,
    Collection,
    Members,
    Extract,
}

pub fn builtin_form(builtin: &Builtin) -> BuiltinForm {
    match builtin.name {
        "MEMBERS" => BuiltinForm::Members,
        "EXTRACT" | "EXTRACTONE" => BuiltinForm::Extract,
        "MAP" | "FILTER" | "REDUCE" | "GROUPBY" | "KEYBY" => BuiltinForm::Collection,
        name if movement_parser::surface::table::keyed_sort(name).is_some() || CollectionOp::added(name).is_some() => BuiltinForm::Collection,
        _ => BuiltinForm::Value,
    }
}

/// `CalleeResolution`.
pub enum Callee {
    /// The program declares it, under this name.
    Declared(String),
    /// A built-in.
    Builtin { builtin: &'static Builtin },
    Unknown,
}

use crate::types::field::Ty;
use crate::types::infer::Typing;
use crate::types::narrowing::{condition_proofs, negative_condition_proofs};
use crate::types::position::{ClosureParam, ClosureType, PlaneType, Position, ReturnShape, describe_position};

/// A call's argument rules, before its result is typed, in the order
/// `typeFunctionCall` reads them: a closure handed where a value is read,
/// then each argument against the built-in's signature
/// (`checkBuiltinArgs`). True when a closure was refused: the call then has
/// no type, and no later rule reads it.
pub fn check_call_operands(typing: &mut Typing, call: &Expression, function: &str, args: &[Expression], operands: &[Option<Ty>]) -> bool {
    let Some(builtin) = crate::types::stdlib::value_builtin(function) else { return false };
    if refuse_closure_operands(typing, builtin, call, args, operands) {
        return true;
    }
    check_builtin_args(typing, builtin, operands, args);
    false
}

/// A standard-library call's own argument rules, after its result is typed
/// (`checkStdlibLiteralArgs`, `checkStdlibRecordArg`, `checkStdlibWholeValueArg`).
pub fn check_stdlib_args(typing: &mut Typing, function: &str, args: &[Expression], operands: &[Option<Ty>]) {
    check_stdlib_literal_args(typing, function, args);
    let call = movement_parser::surface::phrase::spell_code(&function.to_ascii_uppercase());
    for (compared, what) in crate::types::list_functions::compared_with_eq(function, operands) {
        if crate::families::values::require_transparent(typing, Some(&compared), &format!("{what} {call} compares with `==`, which compares plain values")) {
            break;
        }
    }
    if let Some(spec) = stdlib_function_by_id(function) {
        crate::families::records::check_stdlib_record_arg(typing, spec, args, operands);
        crate::families::records::check_stdlib_whole_value_arg(typing, spec, operands);
    }
}

/// `refuseClosureOperands` for a built-in's arguments:
/// a closure handed where a value is read. A `function` parameter takes one.
fn refuse_closure_operands(typing: &mut Typing, builtin: &Builtin, whole: &Expression, args: &[Expression], operands: &[Option<Ty>]) -> bool {
    let read: Vec<(&Expression, Option<&Ty>)> = args
        .iter()
        .zip(operands)
        .enumerate()
        .filter(|(index, _)| builtin.param_at(*index).is_none_or(|param| param.ty != ParamType::Function))
        .map(|(_, (arg, ty))| (arg, ty.as_ref()))
        .collect();
    typing.refuse_closure_operands(&read, whole, &format!("handed to {}", movement_parser::surface::table::written(builtin.name)))
}

/// `checkBuiltinArgs`: each argument a value of the kind its parameter
/// takes. A record or a json value is the rule every value-reading site
/// shares; an argument nobody can type stays silent here, and the typed
/// rewrite refuses it where its parameter does (`Param::untyped`).
fn check_builtin_args(typing: &mut Typing, builtin: &Builtin, args: &[Option<Ty>], exprs: &[Expression]) {
    for (index, ty) in args.iter().enumerate() {
        let Some(param) = builtin.param_at(index) else { continue };
        // The typed rewrite's refusal names the call that takes a list and
        // has the fix: one diagnostic, not two (nor the record or opaque
        // value rule's over what the list holds).
        if exprs.get(index).is_some_and(|expr| left_to_the_rewrite((builtin, index), expr, ty.as_ref())) {
            continue;
        }
        // A dict is read for its keys and values, whose shapes it carries: it
        // is checked as a dict, not as one plain value. A list whose members
        // are never read is checked as a list, whatever its members are, and
        // a list of lists or of pairs as a list whose members are lists.
        let read_whole = reads_as_value(param.ty);
        if !read_whole && !matches!(param.ty, ParamType::Dict | ParamType::AnyList | ParamType::Nested) {
            continue;
        }
        if let Some(expr) = exprs.get(index)
            && check_member_type(typing, builtin.name, param, expr, ty.as_ref())
        {
            continue;
        }
        if read_whole && ty.as_ref().is_some_and(|ty| crate::families::values::require_transparent(typing, Some(ty), &format!("handed to {}", movement_parser::surface::table::written(builtin.name)))) {
            continue;
        }
        if let Some(expr) = exprs.get(index)
            && refuse_maybe_record_for_builtin(typing, builtin, param, ty.as_ref(), expr)
        {
            continue;
        }
        let Some(ty) = ty else { continue };
        if param_accepts(param.ty, ty) {
            if param.ty == ParamType::Number
                && !crate::types::stdlib::passes_absence_on(builtin, index)
                && let Some(expr) = exprs.get(index)
            {
                let reader = crate::families::values::NumberReader::Param { builtin: builtin.name, param: param.name };
                crate::families::values::refuse_absent_number(typing, expr, Some(ty), &reader);
            }
            if param.ty == ParamType::Text
                && crate::types::text_functions::tests_its_text(builtin.name)
                && let Some(expr) = exprs.get(index)
            {
                crate::families::values::refuse_absent_text(typing, expr, ty, builtin.name, param.name);
            }
            continue;
        }
        typing.report(
            codes::BUILTIN_ARG_TYPE,
            format!(
                "{}'s '{}' takes {}, and this is {} — {}",
                builtin.name,
                param.name,
                describe_param_type(param.ty),
                spell_type(strip_absent(ty)),
                builtin.describe()
            ),
        );
    }
}

/// Whether the typed rewrite refuses `arg` handed to a parameter that
/// leaves it `respelled`: the test it reads too (families::members).
fn left_to_the_rewrite((builtin, index): (&Builtin, usize), arg: &Expression, ty: Option<&Ty>) -> bool {
    use crate::types::stdlib::Respelled;
    let Some(param) = builtin.param_at(index) else { return false };
    match param.respelled {
        Respelled::Converted => crate::families::typed_spelling::converted(builtin, index, &crate::families::members::one_value(arg, ty)).is_some(),
        Respelled::Takes => crate::families::typed_spelling::takes_rewrite(builtin, index, &crate::families::members::one_value(arg, ty)).is_some(),
        Respelled::Retired => !matches!(
            crate::families::members::one_value(arg, ty),
            crate::families::members::OneValue::Json | crate::families::members::OneValue::Nothing | crate::families::members::OneValue::Untyped
        ),
        Respelled::No => false,
        Respelled::List => crate::families::members::is_list_value(arg, ty),
        Respelled::NotText { .. } | Respelled::TextPart { .. } => crate::families::members::is_written_as_text(&crate::families::members::one_value(arg, ty)),
        Respelled::TextMembers => crate::families::members::members_of(arg, ty).is_some_and(|m| crate::families::members::members_written_as_text(&m)),
    }
}

/// The member rule: a parameter that takes a list of one type
/// (`Number.sum`'s list of numbers) holds each member to it, as TypeScript
/// holds a `number[]` parameter. What the members are is
/// `families::members`, which a retired fold's rewrite reads too. A walk read
/// for a field is its members' list; an empty list has no member to refuse;
/// an absent member is skipped. True when the argument was a list, or one the
/// checker could not type: anything else is the signature's ordinary
/// mismatch.
fn check_member_type(typing: &mut Typing, name: &str, param: &crate::types::stdlib::Param, arg: &Expression, ty: Option<&Ty>) -> bool {
    let Some(takes) = param.ty.members() else { return false };
    let Some(members) = crate::families::members::members_of(arg, ty) else { return false };
    // A list that reads a name nothing binds, or that is itself refused
    // (`ai(…)`, removed), is refused once, where it is.
    if ty.is_none() && (crate::families::members::reads_an_unbound_name(arg, typing.env) || typing.diagnostics.iter().any(|d| d.severity.is_none())) {
        return true;
    }
    if !members.fit(takes) {
        // A list of another type the family has a function for names it, and
        // is not converted (`Number.sort` of text names `Text.sort`).
        let sibling = match &members.kind {
            crate::families::members::MemberKind::Of(of) => movement_parser::surface::table::sibling(name, *of).map(|sibling| format!("; `{sibling}` takes such a list")),
            _ => None,
        };
        let written = written_argument(typing, arg).filter(|_| sibling.is_none());
        let explained = crate::families::members::explained(&members, &[crate::families::members::Conversion::to(takes, None).ranked_if(Some(name))], written.as_deref(), movement_parser::surface::table::OverText::Converted);
        typing.report(codes::BUILTIN_ARG_TYPE, format!("{name} takes {}, and {explained}{}", describe_param_type(param.ty), sibling.unwrap_or_default()));
    }
    true
}

/// The text of the call argument that lowers to `arg`, as the slot writes it.
/// `None` where no call in `written` has one (inside a walk's brackets; a
/// nested call hoisted out of the slot), so the message prints no remedy
/// rather than one over text that is not the author's.
fn written_argument(typing: &Typing, arg: &Expression) -> Option<String> {
    if let Some(name) = crate::types::narrowing::bare_name(arg).filter(|name| is_nested_call_name(name)) {
        return typing.hoisted.get(name).cloned();
    }
    let written = typing.written.as_deref()?;
    let tree = movement_parser::expr::parse_expression(written).ok()?;
    let src = movement_parser::util::utf16::Utf16::new(written);
    let mut found = None;
    let mut visit = vec![&tree];
    while let Some(node) = visit.pop() {
        if let MExpr::Call { args, .. } = node {
            for a in args {
                if found.is_none() && movement_parser::lowering::lower_expression(&a.value, written).is_ok_and(|lowered| is_the_written(arg, &lowered, &typing.hoisted)) {
                    let at = a.value.at();
                    found = Some(src.text(at.start, at.end));
                }
            }
        }
        visit.extend(value_children(node));
    }
    found
}

/// Whether `lowered`, an argument as the author wrote it, is `arg`, which was
/// lowered from the slot with its nested calls hoisted to names: a hoisted
/// name in `arg` is the call it stands for, as written.
fn is_the_written(arg: &Expression, lowered: &Expression, hoisted: &HashMap<String, String>) -> bool {
    use serde_json::Value;
    fn same(arg: &Value, written: &Value, hoisted: &HashMap<String, String>) -> bool {
        let named = match arg.get("type").and_then(Value::as_str) {
            Some("property") => arg.get("propertyTypeId"),
            Some("alias_ref") => arg.get("name"),
            _ => None,
        };
        if let Some(call) = named.and_then(Value::as_str).and_then(|name| hoisted.get(name)) {
            let Ok(tree) = movement_parser::expr::parse_expression(call) else { return false };
            return movement_parser::lowering::lower_expression(&tree, call).ok().and_then(|e| serde_json::to_value(e).ok()).is_some_and(|call| &call == written);
        }
        match (arg, written) {
            (Value::Object(a), Value::Object(w)) => a.len() == w.len() && a.iter().all(|(key, value)| w.get(key).is_some_and(|other| same(value, other, hoisted))),
            (Value::Array(a), Value::Array(w)) => a.len() == w.len() && a.iter().zip(w).all(|(value, other)| same(value, other, hoisted)),
            (a, w) => a == w,
        }
    }
    if hoisted.is_empty() {
        return arg == lowered;
    }
    let (Ok(arg), Ok(written)) = (serde_json::to_value(arg), serde_json::to_value(lowered)) else { return false };
    same(&arg, &written, hoisted)
}

/// `refuseMaybeRecordForBuiltin`: a value that MAY be a record (or a file)
/// and may be something else — `ROUND(COALESCE(org, 1))` — handed to a
/// built-in's argument that does not take one. Its type cannot say it; what
/// it may hold does. Refused. True when it fired.
fn refuse_maybe_record_for_builtin(typing: &mut Typing, builtin: &Builtin, param: &crate::types::stdlib::Param, ty: Option<&Ty>, expr: &Expression) -> bool {
    use crate::types::field::BaseKind;
    let takes_file = param.ty == ParamType::File;
    let shown = ty.map(crate::types::field::base_kinds).unwrap_or_default();
    let hidden = top_level_handles(typing.may_hold_type(expr).as_ref()).into_iter().find(|handle| {
        let kind = if matches!(handle, Ty::File) { BaseKind::File } else { BaseKind::Record };
        !(kind == BaseKind::File && takes_file) && !shown.contains(&kind)
    });
    let Some(hidden) = hidden else { return false };
    let file = matches!(hidden, Ty::File);
    let message = format!(
        "{}'s '{}' takes {}, but this may be {} — {}, not a value, and such a union is not {}, as in TypeScript. {}, or fill every arm with a value",
        builtin.name,
        param.name,
        describe_param_type(param.ty),
        spell_type(&hidden),
        if file { "a file" } else { "a record" },
        describe_param_type(param.ty),
        if file {
            "Pass its text ('READ(f)')".to_string()
        } else {
            narrow_to_record_remedy()
        }
    );
    typing.report(codes::CALL_ARG_MAYBE_RECORD, message);
    true
}

/// `topLevelHandles`: the records and files a value is, through a union's arms.
fn top_level_handles(ty: Option<&Ty>) -> Vec<Ty> {
    let Some(ty) = ty else { return Vec::new() };
    match strip_absent(ty) {
        record @ Ty::Record(_) => vec![record.clone()],
        Ty::File => vec![Ty::File],
        Ty::Union(members) => members.iter().flat_map(|m| top_level_handles(Some(m))).collect(),
        _ => Vec::new(),
    }
}

/// A literal argument a standard-library function parses: what it is, and
/// what is wrong with a written one (`None` when nothing is, or when this
/// checker cannot tell).
struct LiteralArg {
    index: usize,
    what: &'static str,
    check: fn(&str, &dyn crate::types::infer::TypeEnv) -> Option<String>,
}

/// `literalArgs` of each standard-library function that has them, with its
/// signature.
fn literal_args_of(id: &str) -> Option<(&'static str, &'static [LiteralArg])> {
    const FORMAT: &[LiteralArg] = &[LiteralArg { index: 1, what: "the format pattern", check: check_date_format_pattern }];
    const TODAY: &[LiteralArg] = &[LiteralArg { index: 0, what: "the time zone", check: check_time_zone }];
    const AT: &[LiteralArg] = &[
        LiteralArg { index: 1, what: "the time of day", check: check_wall_clock_time },
        LiteralArg { index: 2, what: "the time zone", check: check_time_zone },
    ];
    const SERIALISE: &[LiteralArg] = &[LiteralArg { index: 1, what: "the format", check: check_serialise_format }];
    const NUMBER_FORMAT: &[LiteralArg] = &[LiteralArg { index: 1, what: "the format style", check: check_number_format_style }];
    Some(match id.to_ascii_lowercase().as_str() {
        "date.format" => ("DATE.FORMAT(value, pattern)", FORMAT),
        "datetime.format" => ("DATETIME.FORMAT(datetime, pattern)", FORMAT),
        "date.today" => ("DATE.TODAY(zone)", TODAY),
        "datetime.at" => ("DATETIME.AT(date, time, zone)", AT),
        "text.serialise" => ("TEXT.SERIALISE(value, format)", SERIALISE),
        "number.format" => ("NUMBER.FORMAT(number, style)", NUMBER_FORMAT),
        _ => return None,
    })
}

/// `checkStdlibLiteralArgs`: a parsed argument is written down, and parses.
fn check_stdlib_literal_args(typing: &mut Typing, id: &str, args: &[Expression]) {
    let Some((signature, declared)) = literal_args_of(id) else { return };
    for literal in declared {
        let Some(arg) = args.get(literal.index) else { continue };
        let Expression::Static { value: StaticValue::String(written) } = arg else {
            typing.report(
                codes::STDLIB_ARG_NOT_LITERAL,
                format!("{signature} reads {}, so it has to be written down — a computed one can't be checked here, and a mistake in it would show up in the output instead. Write the text in place.", literal.what),
            );
            continue;
        };
        if let Some(problem) = (literal.check)(written, typing.env) {
            typing.report(codes::STDLIB_ARG_INVALID, problem);
        }
    }
}

const DATE_FORMAT_TOKENS: &[&str] = &["YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "D", "dddd", "ddd", "HH", "H", "mm", "m", "ss", "s"];

/// `checkDateFormatPattern`: every run of letters splits, where the letter
/// changes, into tokens.
fn check_date_format_pattern(pattern: &str, _env: &dyn crate::types::infer::TypeEnv) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_alphabetic() {
            i += 1;
        }
        let part: String = chars[start..i].iter().collect();
        let mut runs = Vec::new();
        let mut j = start;
        while j < i {
            let k = (j..i).find(|&k| chars[k] != chars[j]).unwrap_or(i);
            runs.push(chars[j..k].iter().collect::<String>());
            j = k;
        }
        if runs.iter().all(|run| DATE_FORMAT_TOKENS.contains(&run.as_str())) {
            continue;
        }
        let closest = closest_date_format_token(&part).map(|t| format!(" Did you mean '{t}'?")).unwrap_or_default();
        return Some(format!(
            "'{part}' isn't a date format token.{closest} The tokens are {} (year, month, day, weekday, hour, minute, second); anything that is not a letter is printed as written.",
            DATE_FORMAT_TOKENS.join(", ")
        ));
    }
    None
}

/// `closestDateFormatToken`: same case first, then the same letter; the one
/// closest in length, the earliest on a tie.
fn closest_date_format_token(run: &str) -> Option<&'static str> {
    let head = run.chars().next()?;
    let same_case: Vec<&str> = DATE_FORMAT_TOKENS.iter().copied().filter(|t| t.starts_with(head)).collect();
    let same_letter = if same_case.is_empty() {
        DATE_FORMAT_TOKENS.iter().copied().filter(|t| t.chars().next().is_some_and(|c| c.eq_ignore_ascii_case(&head))).collect()
    } else {
        same_case
    };
    let length = run.chars().count();
    same_letter.into_iter().reduce(|best, t| if t.len().abs_diff(length) < best.len().abs_diff(length) { t } else { best })
}

/// `checkTimeZone`: a zone the host's zone database knows.
fn check_time_zone(zone: &str, env: &dyn crate::types::infer::TypeEnv) -> Option<String> {
    match env.is_zone(zone) {
        Some(known) if zone.is_empty() || !known => {
            Some(format!("'{zone}' is not a recognised IANA time zone (e.g. \"Europe/London\", \"America/New_York\", \"UTC\")"))
        }
        _ => None,
    }
}

/// `wallClockTimeError`: a 24-hour `HH:mm` reading.
fn check_wall_clock_time(time: &str, _env: &dyn crate::types::infer::TypeEnv) -> Option<String> {
    let b = time.trim().as_bytes();
    let ok = b.len() == 5
        && b[2] == b':'
        && matches!((b[0], b[1]), (b'0' | b'1', b'0'..=b'9') | (b'2', b'0'..=b'3'))
        && matches!((b[3], b[4]), (b'0'..=b'5', b'0'..=b'9'));
    (!ok).then(|| format!("'{time}' is not a time of day — write it as 24-hour HH:mm (e.g. \"07:00\", \"18:30\")"))
}

fn check_serialise_format(format: &str, _env: &dyn crate::types::infer::TypeEnv) -> Option<String> {
    if format == "JSON" {
        return None;
    }
    let near = if format.eq_ignore_ascii_case("JSON") { "did you mean \"JSON\"? " } else { "" };
    Some(format!("'{format}' isn't a format TEXT.SERIALISE writes — {near}the formats are \"JSON\"."))
}

fn check_number_format_style(style: &str, _env: &dyn crate::types::infer::TypeEnv) -> Option<String> {
    (!matches!(style, "compact" | "grouped")).then(|| format!("'{style}' isn't a number format style — write \"compact\" or \"grouped\"."))
}

/// `spanWithin`: the place `pos` (a UTF-16 offset into the slot's text)
/// stands in the file, through to the slot's end.
pub fn span_within(slot: &ExprSlot, pos: Option<usize>) -> Span {
    let units: Vec<u16> = slot.raw.encode_utf16().collect();
    let Some(pos) = pos.filter(|p| *p <= units.len()) else { return slot.span };
    let Loc { mut line, mut col } = slot.span.start;
    for unit in &units[..pos] {
        if *unit == u16::from(b'\n') {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    Span { start: Loc { line, col }, end: slot.span.end }
}

impl Checker<'_> {
    /// `reportSlotError`: a slot the expression grammar could not read or
    /// lower. A closure held as a list's element or a map's value is refused
    /// as a closure kept as data.
    pub fn report_slot_error(&mut self, error: &SlotError, slot: &ExprSlot) {
        if let Some(held) = error.held_as_data {
            let place = match held {
                HeldAsData::List => "a list's element is",
                HeldAsData::Map => "a map's value is",
            };
            self.report(codes::CLOSURE_NOT_DATA, crate::types::field::closure_not_data_message(place), span_within(slot, error.pos));
            return;
        }
        self.report(error.code.as_deref().unwrap_or(codes::EXPR_PARSE), error.message.clone(), span_within(slot, error.pos));
    }

    /// `checkPathHead`'s refusal of the probe its hops are read through.
    pub fn report_head_parse_error(&mut self, error: &SlotError, span: Span) {
        match &error.code {
            Some(code) => self.report(code, error.message.clone(), span),
            None => self.report(codes::EXPR_PARSE, format!("Invalid traversal path: {}", error.message), span),
        }
    }
}

/// The arguments of a call of the tree's `SORT`.
fn sort_args(e: &MExpr) -> Option<&[movement_parser::tree::CallArg]> {
    let MExpr::Call { callee, args, .. } = e else { return None };
    let MExpr::Name { name, .. } = callee.as_ref() else { return None };
    name.text.eq_ignore_ascii_case("SORT").then_some(args.as_slice())
}

fn is_direction(e: &MExpr) -> bool {
    matches!(e, MExpr::Name { name, .. } if name.text.eq_ignore_ascii_case("ASC") || name.text.eq_ignore_ascii_case("DESC"))
}

/// `sortKeyOf`: `SORT(xs, key)`'s key, read once per member.
pub fn sort_key_of(e: &MExpr) -> Option<&MExpr> {
    let args = sort_args(e)?;
    let key = &args.get(1)?.value;
    if is_direction(key) && args.len() == 2 { None } else { Some(key) }
}

/// `SORT(xs, DESC)`'s order: its last argument, `ASC` or `DESC`, after the
/// list (`/^(ASC|DESC)$/i`, as the lowering reads it).
pub fn sort_order_of(e: &MExpr) -> Option<&MExpr> {
    let args = sort_args(e)?;
    args.get(1..).and_then(|rest| rest.last()).map(|a| &a.value).filter(|last| is_direction(last))
}

/// `valueChildren` (nested_calls.ts): the sub-expressions read once, as
/// values, where `e` is evaluated.
pub fn value_children(e: &MExpr) -> Vec<&MExpr> {
    use movement_parser::tree::ListElement;
    match e {
        MExpr::String { parts, .. } => parts
            .iter()
            .filter_map(|p| match p {
                StringPart::Expr(e) => Some(e),
                StringPart::Text(_) => None,
            })
            .collect(),
        MExpr::Paren { expr, .. } => vec![expr],
        MExpr::List { elements, .. } => elements
            .iter()
            .map(|x| match x {
                ListElement::Expr(e) => e,
                ListElement::Spread(spread) => &spread.expr,
            })
            .collect(),
        MExpr::Map { entries, .. } => entries
            .iter()
            .map(|x| match x {
                MapMember::Entry { value, .. } => value,
                MapMember::Spread(spread) => &spread.expr,
            })
            .collect(),
        MExpr::Member { object, .. } => vec![object],
        MExpr::Index { object, index, .. } => vec![object, index],
        MExpr::Call { args, .. } => {
            let key = sort_key_of(e);
            args.iter().map(|a| &a.value).filter(|v| key.is_none_or(|k| !std::ptr::eq(*v, k))).collect()
        }
        MExpr::Path { root, .. } => root.iter().map(|r| r.as_ref()).collect(),
        MExpr::Unary { operand, .. } | MExpr::Exists { operand, .. } | MExpr::Within { operand, .. } => vec![operand],
        MExpr::Binary { left, right, .. } => vec![left, right],
        MExpr::Where { source, .. } => vec![source],
        MExpr::Is { subject, .. } => vec![subject],
        MExpr::If { condition, then, else_, .. } => {
            let mut children: Vec<&MExpr> = vec![condition, then];
            children.extend(else_.as_deref());
            children
        }
        _ => Vec::new(),
    }
}

/// `nestedCalls`: the outermost calls `runs` picks, left to right.
fn nested_calls<'t>(tree: &'t MExpr, runs: &dyn Fn(&MExpr) -> bool, into: &mut Vec<&'t MExpr>) {
    if matches!(tree, MExpr::Call { .. }) && runs(tree) {
        into.push(tree);
        return;
    }
    for child in value_children(tree) {
        nested_calls(child, runs, into);
    }
}

/// The tests the engine has passed when it reaches `target` inside `tree`,
/// outermost first, each with whether it held: the left side of every `&&`
/// above it (held), of every `||` (failed), and a conditional's condition
/// (held for its `then`, failed for its `else`). The engine reaches no
/// operand it does not need (movement-engine nested.rs, `short_circuit_of`).
/// A later `coalesce` argument is reached when the earlier ones are absent,
/// which proves nothing present. False when `target` is not inside `tree`.
fn tests_passed_before<'t>(tree: &'t MExpr, target: At, passed: &mut Vec<(&'t MExpr, bool)>) -> bool {
    let at = tree.at();
    if at == target {
        return true;
    }
    if target.start < at.start || at.end < target.end {
        return false;
    }
    let after = |test: &'t MExpr, held: bool, operand: &'t MExpr, passed: &mut Vec<(&'t MExpr, bool)>| {
        passed.push((test, held));
        let found = tests_passed_before(operand, target, passed);
        if !found {
            passed.pop();
        }
        found
    };
    match tree {
        MExpr::Binary { op: op @ (BinaryOp::And | BinaryOp::Or), left, right, .. } => {
            tests_passed_before(left, target, passed) || after(left, *op == BinaryOp::And, right, passed)
        }
        MExpr::If { condition, then, else_, .. } => {
            tests_passed_before(condition, target, passed)
                || after(condition, true, then, passed)
                || else_.as_deref().is_some_and(|else_| after(condition, false, else_, passed))
        }
        _ => value_children(tree).into_iter().any(|child| tests_passed_before(child, target, passed)),
    }
}

/// `hoistingMemberReads`' widening: the calls whose value a member access reads.
fn member_read_calls(tree: &MExpr, into: &mut Vec<At>) {
    if let MExpr::Member { object, .. } = tree
        && let MExpr::Call { callee, .. } = object.as_ref()
        && matches!(callee.as_ref(), MExpr::Name { .. })
    {
        into.push(object.at());
    }
    for child in value_children(tree) {
        member_read_calls(child, into);
    }
}

/// `headHopsExtent`: an extent of a head's probe, placed in the file when it
/// lies within the hops, which the probe carries verbatim. Nothing in the
/// root is placed: the probe's root is a name, or a stand-in for an
/// expression root, which is checked as its own slot (and placed there).
fn head_hops_extent(head: &movement_parser::ast::PathHead, probe_len: usize, at: At) -> Option<Span> {
    let hops_len = head.hops_raw.encode_utf16().count();
    // The probe is the root, the hops, then the probe's own field read.
    let offset = probe_len - ".`__movement_head_probe__`".len() - hops_len;
    if at.start < offset || at.end > offset + hops_len {
        return None;
    }
    let hops = ExprSlot::plain(head.hops_raw.clone(), Span { start: head.hops_at, end: head.span.end });
    Some(span_of_extent(&hops, At { start: at.start - offset, end: at.end - offset }))
}

/// `spanOfExtent`.
pub fn span_of_extent(slot: &ExprSlot, at: At) -> Span {
    Span { start: span_within(slot, Some(at.start)).start, end: span_within(slot, Some(at.end)).start }
}

/// The remedy for a value that may be a record where a value is taken: it
/// fits wherever it is used, so it says "use", not "pass".
pub(crate) fn narrow_to_record_remedy() -> String {
    format!("Narrow it to the record with {} and use a field off it ('r.`Name`')", movement_parser::surface::phrase::spell_word("IS"))
}

/// The callee as written, where `text` is one call (`early(x)`, `web.fetchUrl(x)`).
pub(crate) fn callee_written(text: &str) -> Option<String> {
    let tree = movement_parser::expr::parse_expression(text).ok()?;
    let MExpr::Call { callee, .. } = &tree else { return None };
    let at = callee.at();
    let units: Vec<u16> = text.encode_utf16().collect();
    Some(String::from_utf16_lossy(units.get(at.start..at.end)?))
}

/// `isNestedCallName`: whether `name` is one a nested call was bound to.
pub fn is_nested_call_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| ('\u{E000}'..='\u{F8FF}').contains(&c))
}

/// `nestedCallName`: the name a call hoisted out of an expression is bound
/// to. The TypeScript spells it `#call@<line>:<col>` and rewrites only the
/// slot's tree; Rust rewrites the slot's text and reparses it, so the name is
/// short enough to stand in the call's own place (at least `f()`, three
/// units) and every offset into the rewritten text stays the original's: a
/// backquoted run of private-use characters numbering the call in the file.
/// A name never surfaces in a message (the TypeScript's never does either).
fn nested_call_name(id: usize) -> String {
    const DIGITS: usize = 0xF8FF - 0xE000 + 1;
    let mut digits = Vec::new();
    let mut rest = id;
    loop {
        digits.push(char::from_u32(0xE000 + (rest % DIGITS) as u32).expect("a private-use character"));
        rest /= DIGITS;
        if rest == 0 {
            break;
        }
    }
    digits.into_iter().rev().collect()
}

impl Checker<'_> {
    /// `resolveCallee`: the program's own scopes first, exactly as written
    /// (letter case counts, design §4.1), then the standard library.
    pub fn resolve_callee(&self, written: &str, scope: ScopeId) -> Callee {
        if !matches!(self.scopes.resolve(scope, written), Resolution::Unknown) {
            return Callee::Declared(written.to_string());
        }
        match crate::types::stdlib::builtin_under(written) {
            Some(builtin) if !builtin.name.contains('.') => Callee::Builtin { builtin },
            _ => Callee::Unknown,
        }
    }

    /// `calledClosure`, as a yes or no: the name holds a closure a call runs.
    pub fn calls_closure(&self, symbol: &Symbol) -> bool {
        if symbol.is_closure || symbol.types.pos.as_ref().is_some_and(|p| p.is_closure()) {
            return true;
        }
        if symbol.kind == SymbolKind::Movement || symbol.types.pos.is_some() {
            return false;
        }
        symbol.types.field.as_ref().is_some_and(closure_of_value)
    }

    /// `runsAsCall`: a function the program declares, or a built-in that is
    /// not a value.
    pub fn runs_as_call(&self, call: &MExpr, scope: ScopeId) -> bool {
        let MExpr::Call { callee, .. } = call else { return false };
        // A package's member runs as the plugin it is; one it lacks is read
        // as a call too, so the call's check names the package's members.
        if self.package_member_callee(callee, scope).is_some() {
            return true;
        }
        let MExpr::Name { name, .. } = callee.as_ref() else { return false };
        match self.resolve_callee(&name.text, scope) {
            Callee::Declared(declared) => match self.scopes.resolve(scope, &declared) {
                Resolution::Found(id) => {
                    let symbol = self.scopes.symbol(id);
                    symbol.is_function() || self.calls_closure(symbol)
                }
                _ => false,
            },
            Callee::Builtin { builtin } => builtin_form(builtin) != BuiltinForm::Value,
            Callee::Unknown => false,
        }
    }

    /// `web.fetchUrl` where an expression calls it: the member of a package
    /// imported here, as the one dotted name it is bound to. A local binding
    /// is never a package (design §4.3).
    pub fn package_member_callee(&self, callee: &MExpr, scope: ScopeId) -> Option<String> {
        let MExpr::Member { object, property, .. } = callee else { return None };
        let MExpr::Name { name, .. } = object.as_ref() else { return None };
        if name.quoted || property.quoted || !self.packages.contains_key(&name.text) || !matches!(self.scopes.resolve(scope, &name.text), Resolution::Unknown) {
            return None;
        }
        Some(movement_parser::catalog::packages::member_local(&name.text, &property.text))
    }

    /// `web.fetchUrl` read, not called: the package's member as the one
    /// dotted name its import binds it to, so it is read as a name is (a
    /// function's value, `function_as_value`). As for a call, the head is a
    /// package only when no local binding has its name.
    pub fn package_member_named(&self, head: &str, member: &str, scope: ScopeId) -> Option<String> {
        (self.packages.contains_key(head) && matches!(self.scopes.resolve(scope, head), Resolution::Unknown))
            .then(|| movement_parser::catalog::packages::member_local(head, member))
    }

    /// A function named where one is handed (`map(xs, f)`, `all(f)`): a
    /// dotted name is a package's member only where its head is a package
    /// (`package_member_named`).
    pub fn resolve_named_function(&self, written: &str, scope: ScopeId) -> Resolution {
        match written.split_once('.') {
            Some((head, member)) if self.package_member_named(head, member, scope).is_none() => Resolution::Unknown,
            _ => self.scopes.resolve(scope, written),
        }
    }

    /// The slot's expression, each package member it reads as a value read
    /// as the name it is bound to (`read_package_members`).
    pub fn scoped_expression(&self, slot: &ExprSlot, scope: ScopeId) -> Result<Expression, SlotError> {
        let mut expr = crate::slots::expression_of_slot(slot)?;
        self.read_package_members(&mut expr, scope);
        Ok(expr)
    }

    /// `expr` with each package member it reads as a value written as the
    /// name the member is bound to (`package_member_named`).
    pub fn read_package_members(&self, expr: &mut Expression, scope: ScopeId) {
        use movement_parser::lowering::expression::{ListElement, ObjectMember};
        if let Expression::Traverse { alias_root: Some(head), steps, expression, optional: false } = &*expr
            && steps.is_empty()
            && let Expression::Property { property_type_id, field_only: false } = expression.as_ref()
            && let Some(name) = self.package_member_named(head, property_type_id, scope)
        {
            *expr = Expression::Property { property_type_id: name, field_only: false };
            return;
        }
        let each = |e: &mut Expression| self.read_package_members(e, scope);
        match expr {
            Expression::List { elements } => elements.iter_mut().for_each(|element| match element {
                ListElement::Expression(e) => each(e),
                ListElement::Spread(spread) => each(&mut spread.expression),
            }),
            Expression::Object { entries } => entries.iter_mut().for_each(|entry| match entry {
                ObjectMember::Entry { value, .. } => each(value),
                ObjectMember::Spread(spread) => each(&mut spread.expression),
            }),
            Expression::Arithmetic { left, right, .. } | Expression::Compare { left, right, .. } => {
                each(left);
                each(right);
            }
            Expression::Logical { operands: parts, .. } | Expression::Concat { parts } | Expression::Function { args: parts, .. } => parts.iter_mut().for_each(each),
            Expression::Not { expression } | Expression::Negate { expression } | Expression::Field { expression, .. } => each(expression),
            Expression::Conditional { condition, then, else_ } => {
                each(condition);
                each(then);
                each(else_);
            }
            Expression::At { expression, index } => {
                each(expression);
                each(index);
            }
            // A walk's filters and its reads are fields of what it lands on.
            _ => {}
        }
    }

    /// `hoistNestedCalls`: each call the engine runs inside the slot is
    /// checked as the right-hand side of a binding to a name only the engine
    /// spells, and the slot comes back reading those names in the calls'
    /// places. None when the slot holds no such call.
    pub fn hoist_nested_calls(&mut self, slot: &ExprSlot, scope: ScopeId) -> Option<ExprSlot> {
        let (calls, rewritten) = self.nested_call_rewrite(slot, scope)?;
        let written = self.written_text(slot).to_string();
        self.note_hoisted(&rewritten, written);
        let units: Vec<u16> = slot.raw.encode_utf16().collect();
        let tree = movement_parser::expr::parse_expression(&slot.raw).ok();
        for HoistedCall { at, span, name, callee } in calls {
            // The call is checked where the engine reaches it: under what
            // the tests before it proved, as TypeScript narrows `f(a.x)` on
            // the right of `a != null &&`.
            let reached = self.scope_reaching(tree.as_ref(), at, &rewritten, scope);
            let at_call = reached.unwrap_or(scope);
            if let Some(value) = self.file_value.clone()
                && self.return_stack.is_empty()
            {
                self.report_file_value(&value, &format!("a call to '{callee}'"), span);
            }
            let head = String::from_utf16_lossy(&units[..at.end]);
            let mut bound = crate::checker::Bound::default();
            let reported_before = self.diagnostics.len();
            let parsed = movement_parser::stmt::Parser::new(&head, slot.span.start, true).parse_nested_call_value(at.start);
            match &parsed {
                Ok(value) => {
                    self.open_effect_frame();
                    self.enter_nested_call(slot.span, at);
                    bound = self.check_rvalue(value, at_call, None, span);
                    self.leave_nested_call();
                    let row = self.close_effect_frame();
                    let callee = match value {
                        RValue::Call { call } => Some(&call.callee),
                        RValue::Construct { construct } => Some(&construct.callee),
                        _ => None,
                    };
                    if row.suspends && let Some(callee) = callee {
                        self.report(
                            codes::NESTED_CALL_SUSPENDS,
                            format!("'{callee}' may wait ('await'), and a wait parks the run where it is written — inside an expression there is no place to come back to. Call it on its own line and use the name: `answer = {callee}(…)`"),
                            span,
                        );
                    }
                    self.absorb(row);
                }
                Err(e) => self.report(codes::EXPR_PARSE, format!("{} (line {}, col {})", e.message, e.loc.line, e.loc.col), span),
            }
            let symbol = self.scopes.add_symbol(Symbol::new(&name, SymbolKind::Binding, span));
            self.note_declared(symbol);
            self.scopes.declare(scope, symbol);
            // The name holds what the call hands back, as a binding of it
            // would (`boundCallShape`), typed in the order a binding is.
            // A call whose own check reported an error and left it no type is
            // refused where it is: what it is handed to says nothing more.
            let refused_here = self.diagnostics[reported_before..].iter().any(|d| d.severity.is_none());
            if let Ok(value) = &parsed
                && let Some(mut types) = self.bound_types(Some(&name), value, &bound, at_call)
            {
                types.refused |= refused_here && !types.has_type();
                self.set_types(scope, &name, types);
            } else if refused_here {
                self.set_types(scope, &name, crate::types::scope_env::SymbolTypes { refused: true, ..Default::default() });
            }
            let written = String::from_utf16_lossy(&units[at.start..at.end]);
            let entry = crate::slots::expression_of_slot(&ExprSlot::plain(written.clone(), span)).ok().and_then(|read| {
                let (root, index) = crate::types::narrowing::entry_read(&read)?;
                self.typing_env(scope).entry_read(root, index)
            });
            if let Some(entry) = entry {
                // The name is read once, where it was written, so what was
                // proved there narrows it in the slot's own scope.
                self.narrow_entry_read(&name, &entry, at_call, scope);
                self.entry_reads.insert(name, (entry, written.trim().to_string()));
            }
        }
        Some(rewritten)
    }

    /// A scope under `scope` holding what the tests the engine passes before
    /// it reaches the call at `at` prove present, each test read in the
    /// rewritten slot (an earlier call by the name it was hoisted to). None
    /// when they prove nothing.
    fn scope_reaching(&mut self, tree: Option<&MExpr>, at: At, rewritten: &ExprSlot, scope: ScopeId) -> Option<ScopeId> {
        let mut passed = Vec::new();
        if !tests_passed_before(tree?, at, &mut passed) || passed.is_empty() {
            return None;
        }
        let units: Vec<u16> = rewritten.raw.encode_utf16().collect();
        let mut reached = None;
        for (test, held) in passed {
            let test_at = test.at();
            let Some(text) = units.get(test_at.start..test_at.end).map(String::from_utf16_lossy) else { continue };
            let Ok(test) = crate::slots::expression_of_slot(&ExprSlot::plain(text, rewritten.span)) else { continue };
            let within = reached.unwrap_or(scope);
            let proofs = {
                let env = self.typing_env(within);
                let mut typing = Typing::new(&env, rewritten.span);
                let mut type_of = |o: &Expression| typing.infer(o);
                if held { condition_proofs(&test, &mut type_of) } else { negative_condition_proofs(&test, &mut type_of) }
            };
            if proofs.is_empty() {
                continue;
            }
            let inner = *reached.get_or_insert_with(|| self.scopes.open(Some(scope)));
            self.declare_presence(&proofs, inner, inner);
        }
        reached
    }

    /// `hoistNestedCalls`, the rewrite: each call an expression runs (in
    /// source order), where it is and the name it is hoisted to, and the slot
    /// with each call replaced by its name — padded to the call's length so
    /// every later offset into the text is the original's. The padding goes
    /// before the name, so the name ends where the call did and what follows
    /// the call still follows it (`sort(…)[0]` is the name's `[0]`).
    pub fn nested_call_rewrite(&self, slot: &ExprSlot, scope: ScopeId) -> Option<(Vec<HoistedCall>, ExprSlot)> {
        let tree = movement_parser::expr::parse_expression(&slot.raw).ok()?;
        let mut read = Vec::new();
        member_read_calls(&tree, &mut read);
        let mut calls = Vec::new();
        nested_calls(&tree, &|call| read.contains(&call.at()) || self.runs_as_call(call, scope), &mut calls);
        if calls.is_empty() {
            return None;
        }
        let units: Vec<u16> = slot.raw.encode_utf16().collect();
        let mut rewritten: Vec<u16> = Vec::with_capacity(units.len());
        let mut from = 0;
        let mut hoisted = Vec::new();
        for call in calls {
            let at = call.at();
            let span = span_of_extent(slot, at);
            let name = {
                let mut names = self.nested_call_names.borrow_mut();
                let id = names.len();
                names.entry((span.start.line, span.start.col)).or_insert_with(|| nested_call_name(id)).clone()
            };
            self.nested_call_texts.borrow_mut().insert(name.clone(), String::from_utf16_lossy(&units[at.start..at.end]));
            rewritten.extend_from_slice(&units[from..at.start]);
            let spelled: Vec<u16> = format!("`{name}`").encode_utf16().collect();
            let extent = &units[at.start..at.end];
            let padding = extent.len().saturating_sub(spelled.len());
            for unit in &extent[..padding] {
                rewritten.push(if *unit == u16::from(b'\n') { *unit } else { u16::from(b' ') });
            }
            rewritten.extend_from_slice(&spelled);
            from = at.end;
            let callee = match call {
                MExpr::Call { callee, .. } => match callee.as_ref() {
                    MExpr::Name { name, .. } => name.text.clone(),
                    other => String::from_utf16_lossy(&units[other.at().start..other.at().end]),
                },
                _ => String::new(),
            };
            hoisted.push(HoistedCall { at, span, name, callee });
        }
        rewritten.extend_from_slice(&units[from..]);
        Some((hoisted, ExprSlot::plain(String::from_utf16_lossy(&rewritten), slot.span)))
    }
}

/// A call hoisted out of an expression: where it is, and the name it gets.
pub struct HoistedCall {
    pub at: At,
    pub span: Span,
    pub name: String,
    /// The callee as written (`echo`, `web.fetchUrl`).
    pub callee: String,
}

/// `closureOfValue`: a value that is a closure (every member of a union one).
pub fn closure_of_value(ty: &Ty) -> bool {
    match ty {
        Ty::Record(Some(position)) => position.is_closure(),
        Ty::Union(members) => !members.is_empty() && members.iter().all(closure_of_value),
        _ => false,
    }
}

/// `closuresOfValue`: the closures a value is — a record of closure type, or
/// a union of them; `None` when it may be something else.
pub fn closures_of_value(ty: &Ty) -> Option<Vec<ClosureType>> {
    match ty {
        Ty::Record(Some(position)) => match position.as_ref() {
            Position::Closure(closure) => Some(vec![closure.clone()]),
            _ => None,
        },
        Ty::Union(members) => {
            let mut found: Vec<ClosureType> = Vec::new();
            for member in members.iter() {
                found.extend(closures_of_value(member)?);
            }
            (!found.is_empty()).then_some(found)
        }
        _ => None,
    }
}

/// `CallReading`: how a call reads where it is written.
// A reading handed straight back to its caller and matched at once, never
// stored in bulk: boxing the large variant would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub enum CallReading {
    Function,
    Value(ExprSlot),
    Collection(CollectionOpExpression),
    Members(MembersExpression),
    Refused { code: &'static str, message: String, span: Span },
}

/// `CallPosition`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CallPosition {
    Statement,
    Value,
    Argument,
}

/// `describeArgForm`.
fn describe_arg_form(arg: &CallArg) -> &'static str {
    match arg {
        CallArg::Expr { .. } | CallArg::Call { .. } => "a value",
        CallArg::Closure { .. } => "a function",
        CallArg::Type { .. } => "a type",
        CallArg::Node { .. } => "a node literal",
        CallArg::Write { .. } => "a write",
    }
}

fn args_refusal(message: String, span: Span) -> CallReading {
    CallReading::Refused { code: codes::BUILTIN_ARGS, message, span }
}

/// `readOneCall`.
pub(crate) fn read_one_call(call: &CallStatement, resolution: &Callee, position: CallPosition) -> CallReading {
    let Callee::Builtin { builtin } = *resolution else { return CallReading::Function };
    let callee = &call.callee;
    if call.args.iter().any(|arg| arg.name().is_some()) {
        return args_refusal(format!("'{callee}' is a built-in, and a built-in takes its arguments in order — {}", describe_builtin(builtin)), call.span);
    }
    let form = builtin_form(builtin);
    if position == CallPosition::Argument && form != BuiltinForm::Value
        && let Some(expression) = &call.expression
    {
        return CallReading::Value(expression.clone());
    }
    match form {
        BuiltinForm::Value => {
            // Removed: said once, by its kind in the tree (or, with no prompt
            // to lower, by its library row), not as a value lost.
            let removed = match &call.expression {
                Some(slot) => matches!(crate::slots::expression_of_slot(slot), Ok(movement_parser::lowering::expression::Expression::Llm { .. })),
                None => builtin.name == "AI",
            };
            if removed && (position == CallPosition::Statement || call.expression.is_none()) {
                return CallReading::Refused { code: codes::V5_SPELLING, message: crate::families::values::AI_REMOVED.to_string(), span: call.span };
            }
            if position == CallPosition::Statement {
                return CallReading::Refused {
                    code: codes::BUILTIN_UNUSED,
                    message: format!("'{callee}(…)' computes a value and does nothing else, so as a statement it is lost — bind it (`x = {callee}(…)`) or pass it on"),
                    span: call.span,
                };
            }
            if let Some(misfit) = call.args.iter().find(|arg| !matches!(arg, CallArg::Expr { .. } | CallArg::Call { .. })) {
                return args_refusal(format!("'{callee}' takes values, not {} — {}", describe_arg_form(misfit), describe_builtin(builtin)), call.span);
            }
            match &call.expression {
                Some(expression) => CallReading::Value(expression.clone()),
                None => args_refusal(format!("'{callee}' takes {}", describe_builtin(builtin)), call.span),
            }
        }
        BuiltinForm::Collection => collection_reading(call, builtin),
        BuiltinForm::Members => {
            if position == CallPosition::Statement {
                return CallReading::Refused {
                    code: codes::BUILTIN_UNUSED,
                    message: format!("'{callee}(…)' reads a type's values and does nothing else — bind it: `values = {callee}(<…>)`"),
                    span: call.span,
                };
            }
            match call.args.as_slice() {
                [CallArg::Type { type_, span, .. }] => {
                    CallReading::Members(MembersExpression { type_: type_.clone(), span: call.span, type_span: *span })
                }
                _ => args_refusal(
                    format!("'{callee}' takes one type — a type you declare ({callee}(<Thesis>)) or another field's option set ({callee}(<crm-[:companies]->.`funding_stage`>))"),
                    call.span,
                ),
            }
        }
        BuiltinForm::Extract => {
            args_refusal(format!("'{callee}(…)' is the extraction call — bind what it finds: `found = {callee}(content, Shape)`"), call.span)
        }
    }
}

/// `valueSlot`: a value argument's expression, or why it is not one.
fn value_slot(arg: &CallArg) -> Result<&ExprSlot, String> {
    match arg {
        CallArg::Expr { expr, .. } => Ok(expr),
        CallArg::Call { call, .. } => call.expression.as_ref().ok_or_else(|| format!("a named call is not a value — bind '{}(…)' first", call.callee)),
        other => Err(format!("{} is not a value", describe_arg_form(other))),
    }
}

/// `armOf`: the function argument — a closure written in place, or a function's name.
fn arm_of(arg: &CallArg, spelling: &str) -> Result<ArmExpression, String> {
    match arg {
        CallArg::Closure { closure, span, .. } => Ok(ArmExpression::Closure { closure: closure.clone(), span: *span }),
        CallArg::Expr { expr, .. } => {
            let raw = expr.raw.trim();
            let units: Vec<u16> = raw.encode_utf16().collect();
            // A package's member is named by the one dotted name its import
            // binds (`web.fetchUrl`); whether the head is a package is the
            // scope's to say (`Checker::resolve_named_function`).
            let member = |end: usize| (units.get(end) == Some(&u16::from(b'.'))).then(|| movement_parser::scan::scan_name(&units, end + 1)).flatten();
            match movement_parser::scan::scan_name(&units, 0) {
                Some((name, end)) if end == units.len() => Ok(ArmExpression::Ref { name, span: expr.span }),
                Some((head, end)) if let Some((member, end)) = member(end) && end == units.len() => {
                    Ok(ArmExpression::Ref { name: movement_parser::catalog::packages::member_local(&head, &member), span: expr.span })
                }
                _ => Err(format!("The function for '{spelling}' is a function's name, or a closure (`(x) => {{ … }}`) — not the expression '{raw}'")),
            }
        }
        CallArg::Call { call, .. } => Err(format!(
            "'{0}(…)' CALLS the function here; '{spelling}' is given the function itself, so it can call it. Write '{0}', or wrap the call: `() => {{ {0}(…) }}`",
            call.callee
        )),
        other => Err(format!("The function for '{spelling}' is a function's name, or a closure (`(x) => {{ … }}`) — not {}", describe_arg_form(other))),
    }
}

/// A call as its author wrote it: its callee's name (`sort`, where the
/// tree reads `SORTBY`), and where its callee and the whole call are in the
/// file, read off the parser's tree of the call's text and placed as every
/// fix is (`TreeAt::extent_of`).
pub struct WrittenCall {
    pub callee: String,
    pub callee_at: Span,
    pub at: Span,
}

fn written_call(call: &CallStatement) -> Option<WrittenCall> {
    let slot = call.expression.as_ref()?;
    let tree = movement_parser::expr::parse_expression_raw(&slot.raw).ok()?;
    let MExpr::Call { callee, at, .. } = &tree else { return None };
    let src = movement_parser::util::utf16::Utf16::new(&slot.raw);
    let place = TreeAt::Slot(slot);
    Some(WrittenCall { callee: src.text(callee.at().start, callee.at().end), callee_at: place.extent_of(callee.at())?, at: place.extent_of(*at)? })
}

/// `collectionReading`: `MAP(xs, f)` and its kin, the arguments in the
/// places the op reads them.
fn collection_reading(call: &CallStatement, builtin: &Builtin) -> CallReading {
    let spelling = &call.callee;
    let compare = movement_parser::surface::table::keyed_sort(builtin.name);
    let op = match builtin.name {
        "MAP" => CollectionOp::Map,
        "FILTER" => CollectionOp::Filter,
        "REDUCE" => CollectionOp::Reduce,
        "GROUPBY" => CollectionOp::Groupby,
        _ if compare.is_some() => CollectionOp::Sort,
        name => CollectionOp::added(name).unwrap_or(CollectionOp::Keyby),
    };
    let compare = compare.flatten();
    // `sort` by a function key is spelled `sort` (or `Number.sort`) wherever
    // it is named: the tree's `SORTBY` is no spelling
    // (movement_parser::surface::table::SORT_BY).
    let sort_spelling = crate::families::closures::sort_spelling(compare);
    let added = op.added_name().and_then(movement_parser::surface::table::by_canonical).map(|row| row.current);
    let spelling = if op == CollectionOp::Sort { sort_spelling.as_str() } else { added.unwrap_or(spelling.as_str()) };
    let configurable = op.takes_settings();
    // The function comes second and the rest after it (`map(xs, f, { … })`,
    // `reduce(xs, f, start)`); the tree read here holds them with the
    // function last.
    let shape = if op == CollectionOp::Reduce {
        format!("{spelling}(<collection>, <function>) or {spelling}(<collection>, <function>, <starting value>)")
    } else if op == CollectionOp::Range {
        format!("{spelling}(<from>, <to>, <function>, <starting value>)")
    } else if op == CollectionOp::Map2 {
        format!("{spelling}(<collection>, <collection>, <function>) or {spelling}(<collection>, <collection>, <function>, {{ <settings> }})")
    } else if op.carries() {
        format!("{spelling}(<collection>, <function>, <starting value>)")
    } else if op == CollectionOp::Sort {
        format!("{spelling}(<collection>, <function>) or {spelling}(<collection>, <function>, {{ order: \"desc\" }})")
    } else if configurable {
        format!("{spelling}(<collection>, <function>) or {spelling}(<collection>, <function>, {{ <settings> }})")
    } else {
        format!("{spelling}(<collection>, <function>)")
    };
    let refused = |message: String| args_refusal(message, call.span);
    let args = &call.args;
    let counts = op.arguments();
    if !counts.contains(&args.len()) {
        return refused(if args.len() < counts[0] { format!("'{spelling}' takes {shape} — the function is missing") } else { format!("'{spelling}' takes {shape}") });
    }
    let source = match value_slot(&args[0]) {
        Ok(slot) => slot.clone(),
        Err(why) => return refused(format!("{why} for the collection '{spelling}' reads")),
    };
    // What comes between the collection and the function, in the tree's order.
    let mut between = 1;
    let mut second = None;
    if op.takes_second() {
        match value_slot(&args[1]) {
            Ok(slot) => second = Some(slot.clone()),
            Err(why) => return refused(format!("{why} for the second value '{spelling}' reads")),
        }
        between = 2;
    }
    let (mut init, mut config) = (None, None);
    if op.carries() {
        if args.len() > between + 1 {
            match value_slot(&args[between]) {
                Ok(slot) => init = Some(slot.clone()),
                Err(why) => return refused(format!("{why} for the value '{spelling}' starts from")),
            }
        }
    } else if args.len() == between + 2 {
        match value_slot(&args[between]) {
            Ok(slot) if slot.raw.trim_start().starts_with('{') => config = Some(slot.clone()),
            _ if op == CollectionOp::Sort => {
                return refused(movement_parser::surface::table::sort_settings_rule(spelling));
            }
            _ => {
                return refused(format!(
                    "'{spelling}' takes its settings as a record written in place, after the function — `{spelling}(xs, f, {{ onError: \"warn\", concurrency: 4 }})`"
                ));
            }
        }
    }
    match arm_of(&args[args.len() - 1], spelling) {
        Ok(r#fn) => CallReading::Collection(CollectionOpExpression { op, source, second, init, config, r#fn, compare, span: call.span }),
        Err(why) => refused(why),
    }
}

impl Checker<'_> {
    /// `readCallAt`: how the call reads where it is written. A built-in's
    /// reading also reads every call among its arguments, as an argument.
    pub fn read_call(&self, call: &CallStatement, scope: ScopeId, position: CallPosition) -> CallReading {
        self.note_call_statement(call, scope);
        let reading = read_one_call(call, &self.resolve_callee(&call.callee, scope), position);
        if matches!(reading, CallReading::Function | CallReading::Refused { .. }) {
            return reading;
        }
        for arg in &call.args {
            let CallArg::Call { call: nested, .. } = arg else { continue };
            let inner = self.read_call(nested, scope, CallPosition::Argument);
            if matches!(inner, CallReading::Refused { .. }) {
                return inner;
            }
        }
        reading
    }

    /// The call statement (`checkStatement`'s call case).
    pub fn check_call_statement(&mut self, call: &CallStatement, scope: ScopeId) {
        let reading = self.read_call(call, scope, CallPosition::Statement);
        self.record_call_reading(call.span, scope, &reading);
        match reading {
            CallReading::Function => {
                self.check_call(call, scope);
            }
            CallReading::Collection(collection) => {
                self.check_collection_op(&collection, scope, written_call(call).as_ref());
            }
            CallReading::Refused { code, message, span } => self.report(code, message, span),
            CallReading::Value(expr) => self.check_expr_slot(&expr, scope),
            CallReading::Members(members) => {
                self.check_members(&members, scope);
            }
        }
    }

    /// `checkRValue`'s call case: what a function's call hands back where it
    /// binds (`boundCallShape`'s value), or the collection op it computes;
    /// nothing for a built-in read as a value.
    pub fn check_call_rvalue(&mut self, call: &CallStatement, scope: ScopeId, span: Span) -> crate::checker::Bound {
        let reading = self.read_call(call, scope, CallPosition::Value);
        self.record_call_reading(call.span, scope, &reading);
        match reading {
            CallReading::Function => {
                let returned = self.check_call(call, scope);
                self.note_bound_self_call(&call.callee, span, scope);
                if self.plugin_without_output(&call.callee, scope) {
                    self.report_plugin_hands_back_nothing(&call.callee, span);
                } else if self.callee_returns(&call.callee, scope) == Some(false) {
                    self.report_call_returns_nothing(&call.callee, span);
                } else {
                    self.refuse_call_that_may_return_nothing(&call.callee, scope, span);
                }
                return crate::checker::Bound { returned: Some(returned), ..Default::default() };
            }
            CallReading::Value(expr) => self.check_expr_slot(&expr, scope),
            CallReading::Collection(collection) => {
                let (returned, arms_each_return) = self.check_collection_op_arms(&collection, scope, written_call(call).as_ref());
                return crate::checker::Bound { returned: Some(returned), arms_each_return, ..Default::default() };
            }
            // A closed set's values: a list of its options, in the order declared.
            CallReading::Members(members) => {
                if let Some(list) = self.check_members(&members, scope) {
                    let plane = crate::types::position::PlaneType { field: Some(list), pos: None };
                    return crate::checker::Bound { returned: Some(crate::types::position::ReturnShape { returns: true, plane, may_hold: None }), ..Default::default() };
                }
            }
            CallReading::Refused { code, message, span } => self.report(code, message, span),
        }
        crate::checker::Bound::default()
    }
}

/// Where a checked tree's places are in the file: within a slot, or all at
/// a block head's span.
#[derive(Clone, Copy)]
pub enum TreeAt<'s> {
    Slot(&'s ExprSlot),
    /// A block head, read through its probe (`probe_len` UTF-16 units).
    Head { head: &'s movement_parser::ast::PathHead, probe_len: usize },
}

impl TreeAt<'_> {
    pub fn span_of(&self, at: At) -> Span {
        match self {
            TreeAt::Slot(slot) => span_within(slot, Some(at.start)),
            TreeAt::Head { head, .. } => head.span,
        }
    }

    /// Where an extent of the tree starts in the file, exactly: what a
    /// parser finding there is keyed by (a call's bare name the program
    /// binds, `note_callee`).
    pub fn start_of(&self, at: At) -> Loc {
        self.extent_of(at).map_or_else(|| self.span_of(at).start, |span| span.start)
    }

    /// `extentOf`: where an extent of the tree is exactly, when it has one
    /// place in the file — what an exact rewrite needs.
    pub fn extent_of(&self, at: At) -> Option<Span> {
        match self {
            TreeAt::Slot(slot) => Some(span_of_extent(slot, at)),
            TreeAt::Head { head, probe_len } => head_hops_extent(head, *probe_len, at),
        }
    }

    /// The tree's own place in the file.
    pub fn tree_span(&self) -> Span {
        match self {
            TreeAt::Slot(slot) => slot.span,
            TreeAt::Head { head, .. } => head.span,
        }
    }

    /// One call of this tree, wherever its text is: the tree's own place and
    /// the call's extent within it.
    pub fn call_key(&self, at: At) -> CallKey {
        let tree = match self {
            TreeAt::Slot(slot) => slot.span,
            TreeAt::Head { head, .. } => head.span,
        };
        (crate::families::typed_spelling::span_key(&tree), at.start, at.end)
    }
}

/// `TreeAt::call_key`.
pub type CallKey = ((usize, usize, usize, usize), usize, usize);

/// `children` (expression/lower.ts): every sub-expression of a node.
/// `KG_VALUE(…)` / `KG_EXISTS(…)`: a query text no engine runs.
fn kg_query_retired_message(retired: &str) -> String {
    format!(
        "'{retired}(…)' is retired — it ran a query text against the knowledge graph, and no engine runs one. Walk the graph instead: connect it ('kg = connect graph'), then read along its edges ('kg-[c:Company WHERE …]->')"
    )
}

/// Where an expression tree's visit is: inside a SORT key (each member read
/// apart), inside a resource hop's WHERE, inside what a hop's landing scopes
/// (its WHERE or ORDER BY), and whether a walk here may have no root (the walk
/// of an EXISTS read inside a hop's scope), and inside a WHERE the host
/// judges on each arrival (a listen's, a wait's).
#[derive(Clone, Copy, Default)]
struct Within<'o> {
    per_member: bool,
    in_resource_where: bool,
    in_hop: bool,
    rootless_ok: bool,
    judged: bool,
    /// The functions the write's field this value is written to offers
    /// (`WritableRootSchema::field_functions`): a plain call of one runs
    /// anywhere inside the value, as the engine binds them to all of it.
    offered: &'o [String],
}

/// The walk a head's probe reads a field off, which is the head, and which
/// of its hops' WHEREs the host judges.
#[derive(Clone, Copy)]
struct HeadAt {
    walk: *const MExpr,
    judged: JudgedHops,
}

/// Which hops of a head have a WHERE the host judges on each arrival,
/// where a pure call needs no binding first: none of a run's walk, every one
/// of a listen's, a wait's last.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JudgedHops {
    None,
    All,
    Last,
}

pub fn expression_children(e: &MExpr) -> Vec<&MExpr> {
    use movement_parser::tree::{ClosureBody, EntryValue, LiteralEntry};
    fn entry_values(entries: &[LiteralEntry]) -> impl Iterator<Item = &MExpr> {
        entries.iter().filter_map(|x| match &x.value {
            EntryValue::Expr(v) => Some(v),
            EntryValue::DeclaredEdge(_) => None,
        })
    }
    match e {
        MExpr::Call { callee, args, .. } => std::iter::once(callee.as_ref()).chain(args.iter().map(|a| &a.value)).collect(),
        MExpr::Path { root, hops, .. } => {
            let mut out: Vec<&MExpr> = root.as_deref().into_iter().collect();
            for hop in hops {
                out.extend(hop.where_.as_ref());
                if let Some(config) = &hop.config {
                    out.extend(config.entries.iter().map(|x| match x {
                        MapMember::Spread(s) => &s.expr,
                        MapMember::Entry { value, .. } => value,
                    }));
                }
                out.extend(hop.order_by.as_ref().map(|o| &o.key));
            }
            out
        }
        MExpr::Where { source, predicate, .. } => vec![source, predicate],
        MExpr::Closure { body, .. } => match body.as_ref() {
            ClosureBody::Expr { expr } => vec![expr],
            ClosureBody::Block { .. } => Vec::new(),
        },
        MExpr::Node { entries, .. } => entry_values(entries).collect(),
        MExpr::Graph { entries, spreads, .. } => entry_values(entries).chain(spreads.iter()).collect(),
        MExpr::Mapped { source, body, .. } => vec![source, body],
        MExpr::Lazy { walk, .. } => vec![walk],
        _ => value_children(e),
    }
}

/// `builtinArity`.
fn builtin_arity(builtin: &Builtin) -> (usize, Option<usize>) {
    use crate::types::stdlib::Arity;
    let min = builtin.params.iter().filter(|p| p.arity == Arity::One).count();
    let max = if builtin.params.iter().any(|p| p.arity == Arity::Rest) { None } else { Some(builtin.params.len()) };
    (min, max)
}

/// `nestedMessage`.
pub fn nested_message(callee: &str) -> String {
    format!("'{callee}(…)' runs once where it is written, and a walk's WHERE, ORDER BY and settings are read once per landing — bind it first, then use the name: `answer = {callee}(…)`")
}

/// Why a call in a walk's WHERE or ORDER BY is not taken there: the walk
/// reads those once per record, so only a function that neither waits nor
/// changes anything runs there.
enum NotPerRecord {
    Waits,
    /// What it changes, said whole: "writes to crm".
    Changes(String),
    /// The check cannot tell all it does: the call inside it that it cannot
    /// follow, where one is the cause.
    Unknown(Option<String>),
}

/// A function refused in a walk's WHERE or ORDER BY: what works is the call
/// in the walk's block and the sort or filter after it.
fn per_record_message(callee: &str, why: &NotPerRecord) -> String {
    let why = match why {
        NotPerRecord::Waits => "may wait ('await'), and a walk's WHERE and ORDER BY are read once per record, where a wait has no place to come back to".to_string(),
        NotPerRecord::Changes(what) => format!("{what}, and a walk's WHERE and ORDER BY are read once per record, so only a function that changes nothing is taken there"),
        NotPerRecord::Unknown(Some(inner)) => format!(
            "calls '{inner}(…)', and the check cannot follow that call to see what it does; a walk's WHERE and ORDER BY are read once per record, so only a function known to neither wait nor change anything is taken there"
        ),
        NotPerRecord::Unknown(None) => "may do more than the check can see; a walk's WHERE and ORDER BY are read once per record, so only a function known to neither wait nor change anything is taken there".to_string(),
    };
    format!(
        "'{callee}(…)' {why}. Call it in the walk's block instead, returning each record with its answer (`{{ r: …, s: {callee}(…) }}`), and sort or filter that list after the walk: `Number.sort(list, (x) => x.s)`, `filter(list, (x) => …)`"
    )
}

/// A call of the program's own function, or of a plugin, that a walk's
/// WHERE or ORDER BY makes. Whether it is taken turns on what the function
/// does, the functions it calls included, which is known only once every
/// body has been walked: each is judged when the check ends.
#[derive(Debug, Default)]
pub struct PerRecordCalls {
    /// The functions called so, which the walk's typing types as calls.
    pub taken: Vec<SymbolId>,
    calls: Vec<PerRecordCall>,
}

#[derive(Debug)]
struct PerRecordCall {
    written: String,
    id: SymbolId,
    span: Span,
}

impl PerRecordCalls {
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }
}

/// What a call the function's row says it may do that a walk's WHERE or
/// ORDER BY does not take, where it does one.
fn not_per_record(row: &crate::story::Row) -> Option<NotPerRecord> {
    if row.suspend {
        return Some(NotPerRecord::Waits);
    }
    let on = |names: &[String]| names.join(", ");
    if !row.changes.is_empty() {
        return Some(NotPerRecord::Changes(format!("writes to {}", on(&row.changes))));
    }
    if !row.links.is_empty() {
        return Some(NotPerRecord::Changes(format!("links records on {}", on(&row.links))));
    }
    if let Some(fired) = row.fires.first() {
        return Some(NotPerRecord::Changes(format!("starts '{fired}' as a run of its own")));
    }
    row.partial.then(|| NotPerRecord::Unknown(row.unfollowed.clone()))
}

/// `sortKeyNestedMessage`.
fn sort_key_nested_message(callee: &str) -> String {
    format!("'{callee}(…)' runs once where it is written, and a sort reads its key once per member — every member would sort by that one answer: call it in the function a typed sort ranks the members by")
}

/// A typed sort by a function key (`Number.sort(o.Scores, key)`) inside a
/// walk's brackets, named as written: no binding of it outside the walk can
/// read the hop's record, so no call is offered.
fn keyed_sort_nested_message(sort: &str) -> String {
    format!("'{sort}' by a function runs once where it is written, and a walk's WHERE, ORDER BY and settings are read once per landing: here a sort ranks the members by themselves, with no function")
}

/// `builtinNotRun`.
fn builtin_not_run(builtin: &Builtin) -> Option<&'static str> {
    (builtin.name == "LLM_AGG").then_some(
        "is not run by the movement engine — the run would fail where it is reached, and its instruction never reaches a model. Hand the members to extraction: `extractOne(xs, Summary)?.Text`, where `Summary` is a node whose described text field `Text` says what to write",
    )
}

/// `computedArgNotRead`: the argument a built-in would drop because it is
/// computed, not written in place.
fn computed_arg_not_read<'t>(builtin: &Builtin, args: &'t [movement_parser::tree::CallArg]) -> Option<(&'t MExpr, &'static str)> {
    const QUERY: &str = "reads its query only as text written in place (\"MATCH …\") — a computed query is not read. Write the query out, and pass the values it needs as its parameters ($0, $1, …)";
    let (index, message) = match builtin.name {
        "KG_EXISTS" | "KG_VALUE" => (0, QUERY),
        "JOIN" => (1, "reads its separator only as text written in place (`JOIN(xs, \", \")`) — a computed one is not read"),
        _ => return None,
    };
    let arg = &args.get(index)?.value;
    if is_text_written_in_place(arg) { None } else { Some((arg, message)) }
}

fn is_text_written_in_place(e: &MExpr) -> bool {
    match e {
        MExpr::Paren { expr, .. } => is_text_written_in_place(expr),
        MExpr::String { parts, .. } => parts.iter().all(|p| matches!(p, StringPart::Text(_))),
        _ => false,
    }
}

/// `editDistance`, over UTF-16 units as JavaScript strings index.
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

/// `closestByEditDistance` (meta.ts).
pub fn closest_by_edit_distance(value: &str, candidates: &[String]) -> Option<String> {
    let v: Vec<u16> = value.encode_utf16().collect();
    let mut best: Option<(&String, usize)> = None;
    for candidate in candidates {
        let distance = edit_distance(&v, &candidate.encode_utf16().collect::<Vec<_>>());
        if best.is_none_or(|(_, d)| distance < d) {
            best = Some((candidate, distance));
        }
    }
    let (best, distance) = best?;
    let threshold = 2.max(v.len().max(best.encode_utf16().count()) / 3);
    (distance <= threshold || value.contains(best.as_str()) || best.contains(value)).then(|| best.clone())
}

impl Checker<'_> {
    /// `Scope.functionNames`: every function in scope, innermost first.
    fn function_names(&self, scope: ScopeId) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut at = Some(scope);
        while let Some(id) = at {
            let s = self.scopes.scope(id);
            for symbol in s.symbols.values().map(|id| self.scopes.symbol(*id)) {
                if (symbol.is_function() || symbol.types.pos.as_ref().is_some_and(|p| p.is_closure())) && !names.contains(&symbol.name) {
                    names.push(symbol.name.clone());
                }
            }
            at = s.parent;
        }
        names
    }

    /// `closestFunctionName`.
    pub fn closest_function_name(&self, name: &str, scope: ScopeId) -> Option<String> {
        let mut folded: Vec<(String, String)> = Vec::new();
        // A retired spelling is refused wherever it is written: never offered.
        let offered = |n: &str| movement_parser::surface::table::by_canonical(n).is_none_or(|s| !s.retired);
        let flat = STANDARD_LIBRARY.iter().map(|b| b.name.to_string()).filter(|n| !n.contains('.') && offered(n));
        for candidate in self.function_names(scope).into_iter().chain(flat) {
            let lower = candidate.to_lowercase();
            if !folded.iter().any(|(l, _)| *l == lower) {
                folded.push((lower, candidate));
            }
        }
        let keys: Vec<String> = folded.iter().map(|(l, _)| l.clone()).collect();
        let closest = closest_by_edit_distance(&name.to_lowercase(), &keys)?;
        folded.into_iter().find(|(l, _)| *l == closest).map(|(_, c)| c)
    }

    /// `unknownFunctionMessage`.
    pub fn unknown_function_message(&self, name: &str, scope: ScopeId, corrected: Option<&str>) -> String {
        let offering = self.fields_offering(name);
        if !offering.is_empty() {
            return offered_elsewhere_message(name, &offering);
        }
        // Another language's word for a built-in, or a built-in's member
        // written bare, names the built-in rather than the nearest spelling.
        if let Some(meant) = movement_parser::surface::table::meant(name) {
            return format!("Unknown function '{name}' — {} — a call names a movement or function declared or imported here, or a built-in", meant.hint());
        }
        if let holding @ [_, _, ..] = movement_parser::surface::table::holding(name).as_slice() {
            return format!("Unknown function '{name}' — {} — a call names a movement or function declared or imported here, or a built-in", several_forms_sentence(holding));
        }
        let hint = match (self.closest_function_name(name, scope), corrected) {
            (None, _) => String::new(),
            (Some(closest), Some(corrected)) => format!(" — did you mean '{closest}'? Write '{corrected}'"),
            (Some(closest), None) => format!(" — did you mean '{closest}'?"),
        };
        format!("Unknown function '{name}'{hint} — a call names a movement or function declared or imported here, or a built-in")
    }

    /// The fields of the catalog that offer a function this plain call
    /// names, each as "'Field' of Type", in the catalog's order.
    fn fields_offering(&self, written: &str) -> Vec<String> {
        movement_parser::catalog::snapshot::note_every_schema_read();
        let mut found: Vec<String> = Vec::new();
        for adapter in self.catalog.adapters.values() {
            for schema in adapter.schemas.values() {
                let shapes = schema
                    .writable_roots
                    .iter()
                    .chain(schema.create_shapes.iter().flat_map(|shapes| shapes.iter()))
                    .chain(schema.update_shapes.iter().flat_map(|shapes| shapes.iter()));
                for (type_name, shape) in shapes {
                    let shown = crate::types::position::shown_name(schema, type_name);
                    let variants = shape.discriminated.iter().flat_map(|d| d.variants.iter()).map(|(variant, shape)| (variant.as_str(), shape));
                    for (owner, shape) in std::iter::once((shown, shape)).chain(variants) {
                        for (field, offered) in shape.field_functions.iter().flat_map(|fields| fields.iter()) {
                            let place = format!("'{field}' of {owner}");
                            if is_offered(offered, written) && !found.contains(&place) {
                                found.push(place);
                            }
                        }
                    }
                }
            }
        }
        found
    }

    /// `checkSlotExpression` / `checkExpressionTree`: what the lowering would
    /// otherwise decide silently about an expression's calls and `IF`s.
    pub fn check_slot_expression(&mut self, slot: &ExprSlot, scope: ScopeId, offered: &[String]) {
        let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return };
        let written = self.written_text(slot).to_string();
        self.check_typed_spelling(&tree, (&written, &slot.raw), TreeAt::Slot(slot), scope, None);
        self.check_walk_fields(&tree, (&written, &slot.raw), TreeAt::Slot(slot), scope);
        self.visit_expression_tree(&tree, Within { offered, ..Within::default() }, (TreeAt::Slot(slot), None), scope);
    }

    /// The calls in a block head's hops, read through the probe the head is
    /// parsed as; every place is the head's.
    pub fn check_head_expression(&mut self, probe: &str, head: &movement_parser::ast::PathHead, judged: JudgedHops, scope: ScopeId) {
        let Ok(tree) = movement_parser::expr::parse_expression(probe) else { return };
        // The probe reads a field off the head's walk; that walk is the head.
        let walk = match &tree {
            MExpr::Member { object, .. } => Some(object.as_ref() as *const MExpr),
            _ => None,
        };
        let at_ = TreeAt::Head { head, probe_len: probe.encode_utf16().count() };
        // The head's hops are judged as a walk's in a slot: a field read off
        // a hop's record is typed as that record's.
        self.check_typed_spelling(&tree, (probe, probe), at_, scope, walk.map(|walk| (walk, judged)));
        self.check_walk_fields(&tree, (probe, probe), at_, scope);
        let walk = walk.map(|walk| HeadAt { walk, judged });
        self.visit_expression_tree(&tree, Within::default(), (at_, walk), scope);
    }

    fn visit_expression_tree(&mut self, expr: &MExpr, within: Within, place: (TreeAt, Option<HeadAt>), scope: ScopeId) {
        let Within { per_member, in_resource_where, in_hop, rootless_ok, judged, offered } = within;
        let (at_, head_at) = place;
        let head = head_at.map(|h| h.walk);
        if let MExpr::Path { root, hops, at } = expr {
            self.check_walk_keeps_what_is_written(hops, at_.span_of(*at));
            self.check_resource_walk(root.as_deref(), hops, at_.span_of(*at), head == Some(expr as *const MExpr));
            // A head's own root is the head's to say (`check_path_head`); a
            // rootless `_resources` walk is MOV_RESOURCES_NOT_EXTRACTED.
            if root.is_none()
                && !rootless_ok
                && head != Some(expr as *const MExpr)
                && !hops.last().is_some_and(crate::families::extraction::is_resource_hop)
                && let Some(first) = hops.first()
            {
                self.report(codes::WALK_ROOTLESS, crate::families::walks::rootless_walk_message(&first.label.text), at_.span_of(*at));
            }
        }
        if let MExpr::Path { root: Some(root), hops, at } = expr
            && let MExpr::Name { name, .. } = root.as_ref()
            && head != Some(expr as *const MExpr)
            && let Some(first) = hops.first()
        {
            self.report_walk_off_json(&name.text, &format!("-[:{}]->", first.label.text), at_.span_of(*at), scope);
        }
        if let MExpr::Call { callee, at, .. } = expr
            && let MExpr::Name { name, .. } = callee.as_ref()
            && let Some(retired) = ["KG_VALUE", "KG_EXISTS"].into_iter().find(|r| name.text.eq_ignore_ascii_case(r))
        {
            self.report(codes::KG_QUERY_RETIRED, kg_query_retired_message(retired), at_.span_of(*at));
        }
        if let MExpr::Special { text, at } = expr {
            self.check_special_record_read(text, at_.span_of(*at), at_.extent_of(*at), in_resource_where);
        }
        if let MExpr::If { else_: None, at, .. } = expr {
            self.report(
                codes::IF_WITHOUT_ELSE,
                format!(
                    "this IF has no ELSE, so where its condition fails it is \"\" (empty text), whatever THEN gives — say what it is there: '{}'",
                    self.code("IF … THEN … ELSE … END")
                ),
                at_.span_of(*at),
            );
        }
        // A walk's own WHERE or ORDER BY, read once per record it lands on;
        // a wait's and a listen's are the host's to judge.
        let read_per_record = in_hop && !judged && head_at.is_none_or(|h| matches!(h.judged, JudgedHops::None));
        if let MExpr::Call { callee, args, at } = expr {
            match callee.as_ref() {
                MExpr::Name { name, .. } => {
                    let written = name.text.as_str();
                    if per_member && self.runs_as_call(expr, scope) && !self.is_extract_call(written, scope) {
                        self.report(codes::CALL_NESTED, sort_key_nested_message(written), at_.span_of(*at));
                        return;
                    }
                    // A language's function wins over one the field offers,
                    // as the engine runs a built-in first.
                    let runs_offered = is_offered(offered, written) && matches!(self.resolve_callee(written, scope), Callee::Unknown);
                    if read_per_record && let Some(id) = self.function_called_per_record(written, scope) {
                        self.note_callee(written, at_.start_of(*at), scope);
                        self.call_per_record((written, id), at_.span_of(*at));
                    } else if !runs_offered {
                        self.check_call_in_expression(expr, written, args, at_, scope);
                    }
                }
                MExpr::Member { object, property, .. } => match self.package_member_callee(callee, scope) {
                    Some(member) if read_per_record && let Some(id) = self.function_called_per_record(&member, scope) => {
                        self.note_callee(&member, at_.start_of(*at), scope);
                        self.call_per_record((&member, id), at_.span_of(*at));
                    }
                    // A pure one is the host's to judge in a WHERE it judges,
                    // and any other is refused there by the purity rule. The
                    // host runs it for the function, so what it declares is
                    // the function's.
                    Some(member) if judged => {
                        self.note_callee(&member, at_.start_of(*at), scope);
                        self.record_callable_named(&member, at_.span_of(*at), scope);
                    }
                    Some(member) => self.check_call_in_expression(expr, &member, args, at_, scope),
                    None => {
                        match object.as_ref() {
                            MExpr::Name { name, .. } => self.check_dotted_call(&name.text, (&property.text, object, args), at_, scope, at_.span_of(*at)),
                            // A call after a read (`n.Title.lower(…)`, `walk.Title.lower(…)`): the lowering takes
                            // it for a function inside the read's chain, so nothing else would refuse it.
                            _ => {
                                let key = &property.text;
                                let form = match self.method_as_function(object, (key, args), at_, scope) {
                                    Some(MethodForm::Written(form)) => format!(", here `{form}`"),
                                    Some(MethodForm::Several(forms)) => format!(" ({})", several_forms_sentence(&forms)),
                                    None => String::new(),
                                };
                                self.report(
                                    codes::FUNCTION_UNKNOWN,
                                    format!("'….{key}(…)' calls '{key}' on what a read gives, and there are no methods: a dot on a record or a walk reads a field. A function is called by its name, with the value as an argument{form}"),
                                    at_.span_of(*at),
                                );
                            }
                        }
                    }
                },
                _ => {}
            }
        }
        let key = sort_key_of(expr);
        if let (Some(MExpr::Name { name, .. }), MExpr::Call { at, .. }) = (key, expr) {
            self.note_sort_key(&name.text, at_.start_of(*at), scope);
        }
        // A resource hop's WHERE reads the resource's own fields by bare name.
        let resource_wheres: Vec<&MExpr> = match expr {
            MExpr::Path { hops, .. } => hops.iter().filter(|h| crate::families::extraction::is_resource_hop(h)).filter_map(|h| h.where_.as_ref()).collect(),
            _ => Vec::new(),
        };
        // What a hop's WHERE and ORDER BY read is scoped at the record the hop
        // lands on, and so is an EXISTS's own WHERE; only there does a
        // rootless EXISTS have a record to walk from.
        let hop_scoped: Vec<&MExpr> = match expr {
            MExpr::Path { hops, .. } => hops.iter().flat_map(|h| h.where_.iter().chain(h.order_by.as_ref().map(|o| &o.key))).collect(),
            MExpr::Where { predicate, .. } => vec![predicate.as_ref()],
            _ => Vec::new(),
        };
        // The hops of the head whose WHERE the host judges.
        let judged_wheres: Vec<&MExpr> = match expr {
            MExpr::Path { hops, .. } if head == Some(expr as *const MExpr) => {
                let last = hops.len().saturating_sub(1);
                hops.iter()
                    .enumerate()
                    .filter(|(i, _)| match head_at.map_or(JudgedHops::None, |h| h.judged) {
                        JudgedHops::None => false,
                        JudgedHops::All => true,
                        JudgedHops::Last => *i == last,
                    })
                    .filter_map(|(_, h)| h.where_.as_ref())
                    .collect()
            }
            _ => Vec::new(),
        };
        let exists_walk: Option<&MExpr> = match expr {
            MExpr::Call { callee, args, .. } if matches!(callee.as_ref(), MExpr::Name { name, .. } if name.text.eq_ignore_ascii_case("exists")) => {
                args.first().map(|a| &a.value)
            }
            MExpr::Where { source, .. } if rootless_ok => Some(source.as_ref()),
            _ => None,
        };
        for child in expression_children(expr) {
            let keyed = key.is_some_and(|k| std::ptr::eq(k, child));
            let in_where = in_resource_where || resource_wheres.iter().any(|w| std::ptr::eq(*w, child));
            let scoped = in_hop || hop_scoped.iter().any(|w| std::ptr::eq(*w, child));
            let walked = in_hop && exists_walk.is_some_and(|w| std::ptr::eq(w, child));
            let judged = judged || judged_wheres.iter().any(|w| std::ptr::eq(*w, child));
            let within = Within { per_member: per_member || keyed, in_resource_where: in_where, in_hop: scoped, rootless_ok: walked, judged, offered };
            self.visit_expression_tree(child, within, place, scope);
        }
    }

    /// A function the program declares, or a plugin, called in a walk's
    /// WHERE or ORDER BY, where it would run once per record.
    fn function_called_per_record(&self, written: &str, scope: ScopeId) -> Option<SymbolId> {
        let Callee::Declared(declared) = self.resolve_callee(written, scope) else { return None };
        let Resolution::Found(id) = self.scopes.resolve(scope, &declared) else { return None };
        let symbol = self.scopes.symbol(id);
        (matches!(symbol.kind, SymbolKind::Movement | SymbolKind::Plugin) && !symbol.listen_handler).then_some(id)
    }

    /// A call the walk runs once per record. One that may wait is refused
    /// here, as the walk of its body already says so; any other is typed as
    /// a call, and judged by what it does when the check ends
    /// (`judge_per_record_calls`).
    fn call_per_record(&mut self, (written, id): (&str, SymbolId), span: Span) {
        let waits = match self.scopes.symbol(id).kind {
            SymbolKind::Plugin => self.plugin_function(id, written).is_some_and(|function| {
                matches!(&function.origin, crate::types::position::ClosureOrigin::Plugin { effects: Some(effects), .. } if effects.suspend == Some(true))
            }),
            _ => self.movement_row(id).suspends,
        };
        if waits {
            self.report(codes::CALL_NESTED, per_record_message(written, &NotPerRecord::Waits), span);
            return;
        }
        self.function_as_value(id);
        if !self.per_record.taken.contains(&id) {
            self.per_record.taken.push(id);
        }
        self.per_record.calls.push(PerRecordCall { written: written.to_string(), id, span });
    }

    /// Each call a walk's WHERE or ORDER BY makes, judged by what its
    /// function may do, the functions it calls included (`rows`, as the
    /// function list reads them): taken where it neither waits, writes,
    /// links nor fires and all it does is known; refused, saying which,
    /// where not. A plugin does what it declares; one that declares nothing
    /// is not known.
    pub(crate) fn judge_per_record_calls(&mut self, rows: &std::collections::HashMap<SymbolId, crate::story::Row>) {
        for call in std::mem::take(&mut self.per_record.calls) {
            let why = match self.scopes.symbol(call.id).kind {
                SymbolKind::Plugin => match self.plugin_function(call.id, &call.written).map(|function| function.origin) {
                    Some(crate::types::position::ClosureOrigin::Plugin { effects: Some(declared), .. }) => not_per_record(&crate::story::Row::declared(&declared)),
                    _ => Some(NotPerRecord::Unknown(None)),
                },
                _ => match rows.get(&self.declared_id(call.id)) {
                    Some(row) => not_per_record(row),
                    None => Some(NotPerRecord::Unknown(None)),
                },
            };
            if let Some(why) = why {
                self.report(codes::CALL_NESTED, per_record_message(&call.written, &why), call.span);
            }
        }
    }

    fn is_extract_call(&self, written: &str, scope: ScopeId) -> bool {
        matches!(self.resolve_callee(written, scope), Callee::Builtin { builtin: b } if builtin_form(b) == BuiltinForm::Extract)
    }

    /// `checkDottedCall`: `o.f(…)` where `o` is a name in scope. A name in
    /// scope is no package and no standard namespace, so the call names
    /// nothing to run.
    fn check_dotted_call(&mut self, object: &str, call: (&str, &MExpr, &[movement_parser::tree::CallArg]), at_: TreeAt, scope: ScopeId, span: Span) {
        let (key, object_tree, args) = call;
        // `pdf.render(t)` with no import of `@lf/pdf`: the name says which
        // import is missing.
        if matches!(self.scopes.resolve(scope, object), Resolution::Unknown) && movement_parser::catalog::packages::package_called(&self.catalog.plugins, object).is_some() {
            self.resolve_name(object, span, scope);
            return;
        }
        match self.scopes.resolve(scope, object) {
            Resolution::Found(_) => {}
            Resolution::Unknown => return self.refuse_unbound_dotted_call((object, key), scope, span),
            Resolution::Pending | Resolution::Escaped { .. } => return,
        }
        let function = match self.method_as_function(object_tree, (key, args), at_, scope) {
            Some(MethodForm::Written(form)) => format!("Call a function by name ('{form}')"),
            Some(MethodForm::Several(forms)) => format!("Call a function by name ({})", several_forms_sentence(&forms)),
            None => "Call a function by name".to_string(),
        };
        self.report(
            codes::FUNCTION_UNKNOWN,
            format!("'{object}.{key}(…)' runs '{key}' in '{object}', and '{key}' is no built-in — there is nothing to run there. There are no methods: a dot on a record or map reads a field, and a closure is never held under a key. {function}, or a closure kept in a variable ('g = …', then 'g()')"),
            span,
        );
    }

    /// `Math.max(1, 2)`, where nothing binds `Math`: no run can call it, so it
    /// is refused where it is written, naming the built in meant where the
    /// wrong spellings name one. A field that offers the function runs it at
    /// run, so it is left to the run, as the engine leaves it.
    fn refuse_unbound_dotted_call(&mut self, dotted: (&str, &str), scope: ScopeId, span: Span) {
        let (object, key) = dotted;
        let written = format!("{object}.{key}");
        // A built-in namespace's member, in any letter case, is the typing's
        // and the spelling's to judge.
        if movement_parser::surface::table::NAMESPACES.iter().any(|n| n.eq_ignore_ascii_case(object)) || !self.fields_offering(&written).is_empty() {
            return;
        }
        let known = movement_parser::surface::table::meant(&written).is_some() || movement_parser::surface::table::holding(&written).len() > 1;
        let message = if known {
            self.unknown_function_message(&written, scope, None)
        } else {
            format!(
                "Unknown function '{written}' — nothing is called '{object}' here: no variable, parameter, connection, import or plugin, and no built-in namespace. The namespaces are {}",
                movement_parser::surface::table::NAMESPACES.join(", ")
            )
        };
        self.report(codes::FUNCTION_UNKNOWN, message, span);
    }

    /// A method shaped call (`n.Title.lower("a")`) written as the function
    /// call it was meant as (`Text.lower(n.Title)`), from the program's own
    /// text. A member that lives in more than one namespace (`split` is in
    /// `Text` and in `List`) takes the namespace of the value's type: the one
    /// whose first parameter takes it. Where that type is not known, or two
    /// namespaces take it, no one is picked: each is named. Only where the
    /// call gives the function no more arguments than it takes after the
    /// value, and the value is never absent. Where the form could not check
    /// clean there is none to offer.
    fn method_as_function(&self, object: &MExpr, call: (&str, &[movement_parser::tree::CallArg]), at_: TreeAt, scope: ScopeId) -> Option<MethodForm> {
        let (key, args) = call;
        let TreeAt::Slot(slot) = at_ else { return None };
        if args.iter().any(|a| a.name.is_some()) {
            return None;
        }
        let mut forms: Vec<(&'static str, &'static str)> = movement_parser::surface::table::SPELLINGS
            .iter()
            .filter(|s| !s.old_only && !s.retired && s.current.rsplit('.').next() == Some(key) && s.current.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'))
            .map(|s| (s.current, s.canonical))
            .collect();
        forms.sort_unstable();
        forms.dedup();
        let given = args.len() + 1;
        let fitting: Vec<(&'static str, &'static Builtin)> = forms
            .iter()
            .filter_map(|(form, canonical)| {
                let builtin = crate::types::stdlib::builtin_under(canonical)?;
                builtin.params.first()?;
                let (min, max) = builtin_arity(builtin);
                (given >= min && max.is_none_or(|max| given <= max)).then_some((*form, builtin))
            })
            .collect();
        if fitting.is_empty() {
            return None;
        }
        let lowered = movement_parser::lowering::lower_expression(object, &slot.raw).ok()?;
        let ty = {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, slot.span);
            let ty = typing.infer(&lowered);
            // A read the value itself draws a refusal for (a walk off a record that may be absent) is no value to hand over yet.
            if !typing.diagnostics.is_empty() {
                return None;
            }
            // A `json` value says nothing of what it holds, as an unknown one does.
            ty.filter(|ty| !matches!(strip_absent(ty), Ty::Json))
        };
        let taking: Vec<&'static str> = match &ty {
            Some(ty) => {
                if crate::types::field::is_maybe_absent(Some(ty)) {
                    return None;
                }
                fitting.iter().filter(|(_, builtin)| builtin.params.first().is_some_and(|first| param_accepts(first.ty, ty))).map(|(form, _)| *form).collect()
            }
            None => fitting.iter().map(|(form, _)| *form).collect(),
        };
        match (taking[..].first(), taking.len(), ty.is_some()) {
            (Some(form), 1, true) => {
                let units: Vec<u16> = self.written_text(slot).encode_utf16().collect();
                let text = |at: At| units.get(at.start..at.end).map(String::from_utf16_lossy);
                let mut given = vec![text(object.at())?];
                for arg in args {
                    given.push(text(arg.value.at())?);
                }
                Some(MethodForm::Written(format!("{form}({})", given.join(", "))))
            }
            (_, 0 | 1, _) => None,
            _ => Some(MethodForm::Several(taking)),
        }
    }

    /// `checkCallInExpression`.
    fn check_call_in_expression(
        &mut self,
        call: &MExpr,
        written: &str,
        args: &[movement_parser::tree::CallArg],
        at_: TreeAt,
        scope: ScopeId,
    ) {
        let span = at_.span_of(call.at());
        self.note_callee(written, at_.start_of(call.at()), scope);
        match self.resolve_callee(written, scope) {
            Callee::Builtin { builtin } => {
                // Refused by name, with what replaces it and what that takes
                // (`List.sum`'s refusal): nothing more to say of the call.
                if movement_parser::surface::table::by_canonical(builtin.name).is_some_and(|row| row.retired) {
                    return;
                }
                let form = builtin_form(builtin);
                if form == BuiltinForm::Extract {
                    return;
                }
                if form != BuiltinForm::Value {
                    let message = match movement_parser::surface::table::keyed_sort(written) {
                        Some(Some(compare)) => keyed_sort_nested_message(&movement_parser::surface::table::spell(movement_parser::surface::table::typed_sort(compare).plain)),
                        _ => nested_message(written),
                    };
                    self.report(codes::CALL_NESTED, message, span);
                    return;
                }
                let (min, max) = builtin_arity(builtin);
                let count = args.len();
                if count < min || max.is_some_and(|max| count > max) {
                    if self.arity_replaced.contains(&at_.call_key(call.at())) {
                        return;
                    }
                    let expected = match max {
                        Some(max) if max == min => format!("{min}"),
                        None => format!("at least {min}"),
                        Some(max) => format!("{min} to {max}"),
                    };
                    let plural = if max == Some(1) { "" } else { "s" };
                    self.report(codes::BUILTIN_ARGS, format!("'{written}' takes {expected} argument{plural}, got {count} — {}", describe_builtin(builtin)), span);
                    return;
                }
                if let Some(not_run) = builtin_not_run(builtin) {
                    self.report(codes::BUILTIN_NOT_RUN, format!("'{written}' {not_run}"), span);
                    return;
                }
                if let Some((arg, message)) = computed_arg_not_read(builtin, args) {
                    self.report(codes::BUILTIN_ARGS, format!("'{written}' {message}"), at_.span_of(arg.at()));
                }
            }
            Callee::Declared(declared) => {
                let Resolution::Found(id) = self.scopes.resolve(scope, &declared) else { return };
                let symbol = self.scopes.symbol(id).clone();
                if symbol.is_function() || self.calls_closure(&symbol) {
                    self.report(codes::CALL_NESTED, nested_message(written), span);
                    return;
                }
                if let Some(message) = self.not_a_closure_message(&symbol, written) {
                    self.report(codes::CALL_NOT_MOVEMENT, message, span);
                    return;
                }
                self.report(codes::CALL_NOT_MOVEMENT, format!("'{written}' is {}, not a function — only functions are called", symbol.kind.describe()), span);
            }
            Callee::Unknown => {
                let MExpr::Call { callee, at, .. } = call else { return };
                let slot = match at_ {
                    TreeAt::Slot(slot) => Some(slot),
                    TreeAt::Head { .. } => None,
                };
                let fix = slot.and_then(|slot| self.closest_function_name(written, scope).map(|to| (slot, to))).map(|(slot, to)| {
                    // A built-in is named in the program's own spelling
                    // (`Date.parse` from 5); a name with a space wears backticks.
                    let spelled = if to.chars().any(char::is_whitespace) {
                        format!("`{to}`")
                    } else {
                        movement_parser::surface::table::spell_message(&to)
                    };
                    let units: Vec<u16> = self.written_text(slot).encode_utf16().collect();
                    let c = callee.at();
                    let corrected = format!(
                        "{}{spelled}{}",
                        String::from_utf16_lossy(&units[at.start..c.start]),
                        String::from_utf16_lossy(&units[c.end..at.end])
                    );
                    (corrected, serde_json::json!({ "edits": [{ "span": span_of_extent(slot, c), "text": spelled }] }))
                });
                // A name a field offers is no typo: no other name is offered for it.
                let fix = if self.fields_offering(written).is_empty() { fix } else { None };
                let message = self.unknown_function_message(written, scope, fix.as_ref().map(|(c, _)| c.as_str()));
                let mut diagnostic = crate::diagnostic::Diagnostic::error(codes::FUNCTION_UNKNOWN, message, span);
                diagnostic.fix = fix.map(|(_, edit)| edit);
                self.push(diagnostic);
            }
        }
    }

    /// `notAClosureMessage`: why calling a name that is a value is refused.
    pub fn not_a_closure_message(&self, callee: &Symbol, written: &str) -> Option<String> {
        if !matches!(callee.kind, SymbolKind::Binding | SymbolKind::Param) {
            return None;
        }
        if callee.types.pos.is_some() || self.calls_closure(callee) {
            return None;
        }
        Some(match &callee.types.field {
            None => format!("'{written}' is called, and nothing says it is a function — its type is unknown here. Call a closure whose type the program shows: one bound to a name ('g = label', then 'g()'), or a parameter typed as one ('f: <() => <text>>')"),
            Some(ty) => {
                let tail = if crate::types::field::may_be_closure(Some(ty)) { " — it may not be a closure" } else { ", not a function" };
                format!("'{written}' is called, and it is {}{tail}. Only a closure is called: narrow it to one, or call one whose type the program shows", crate::types::field::spell_type(ty))
            }
        })
    }
}

/// What the method message offers for a call shaped as a method.
enum MethodForm {
    /// The call as the function it was meant as.
    Written(String),
    /// The type of the value does not tell which namespace's function was
    /// meant: each function that could be, as `Text.split`.
    Several(Vec<&'static str>),
}

fn several_forms_sentence(forms: &[&str]) -> String {
    movement_parser::surface::table::in_several_places(forms)
}

/// Whether a plain call named `written` runs one of the functions the
/// field it stands in offers: by the ids the engine compares
/// (`FieldFunctions::has`).
fn is_offered(offered: &[String], written: &str) -> bool {
    let id = movement_parser::lowering::call_id(written);
    offered.iter().any(|name| movement_parser::lowering::field_function_id(name) == id)
}

/// `MOV_FUNCTION_UNKNOWN` for a function a field offers, called where it
/// does not run: anywhere but in the value of that field.
fn offered_elsewhere_message(written: &str, offering: &[String]) -> String {
    format!(
        "'{written}' is no function of the language: it is offered by {}, and runs only as the value written to the field that offers it. Call it in that field's value, or call a function of the language here",
        offering.join(", ")
    )
}

/// `callArgSpan`.
pub(crate) fn call_arg_span(arg: &CallArg) -> Span {
    match arg {
        CallArg::Expr { expr, .. } => expr.span,
        CallArg::Write { write, .. } => write.span,
        CallArg::Node { node, .. } => node.span,
        CallArg::Call { call, .. } => call.span,
        CallArg::Closure { span, .. } | CallArg::Type { span, .. } => *span,
    }
}

/// How a call reaches its callee: run in the caller's own run, or fired as
/// a run of its own.
#[derive(Clone, Copy)]
enum Reach {
    Called,
    Fired,
}

/// A word the grammar reads where it stands (`sleep`, `until`, `race`),
/// which is no function for a fire to name.
fn is_language_word(name: &str) -> bool {
    movement_parser::surface::table::CORE_WORDS.contains(&name)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// How many arguments a function takes, as a count: `2`, or `1 or 2`.
pub fn spell_count(takes: &std::ops::RangeInclusive<usize>) -> String {
    if takes.start() == takes.end() { takes.start().to_string() } else { format!("{} or {}", takes.start(), takes.end()) }
}

/// `takes 2 arguments`, or, with an optional last parameter, `takes 1 or 2
/// arguments (the last, 'o', may be left out)`.
/// The parameters a call's arguments bind (`None`: not known), whether
/// they cross to a module, and whether the call was told to be written by
/// position (its arguments then held to nothing).
#[derive(Default)]
struct Takes {
    params: Option<Vec<ClosureParam>>,
    wire: bool,
    by_position: bool,
}

/// Whether `given` arguments fit every one of `candidates`' counts.
fn arity_fits(candidates: &[&[ClosureParam]], given: usize) -> bool {
    candidates.iter().all(|params| crate::types::position::arity_of(params.iter().map(|p| p.optional)).contains(&given))
}

fn takes_words(params: &[ClosureParam]) -> String {
    let takes = crate::types::position::arity_of(params.iter().map(|p| p.optional));
    match params.last().filter(|p| p.optional) {
        Some(last) => format!("takes {} arguments (the last, '{}', may be left out)", spell_count(&takes), last.name),
        None => format!("takes {} argument{}", takes.end(), plural(*takes.end())),
    }
}

impl Checker<'_> {
    /// `fire Name(arguments)`: checked as the call it wraps, then held to
    /// what a run can start on — a function declared at the top of a file,
    /// handed values and no code.
    pub fn check_fire(&mut self, fire: &FireStatement, scope: ScopeId) {
        let call = &fire.call;
        // No function holds it, so no run would reach it: the file's
        // statements outside its functions only bind names, and a walk's
        // block runs where it is written.
        if self.return_stack.iter().all(|collector| collector.block) {
            self.report_fire_outside_function(&call.callee, call.span);
        }
        let (_, handed) = self.check_call_as(call, scope, Reach::Fired);
        self.note_fire(fire, scope, handed);
        match self.scopes.resolve(scope, &call.callee) {
            Resolution::Found(id) => {
                let symbol = self.scopes.symbol(id);
                match symbol.kind {
                    // Its own diagnostic is the call check's.
                    SymbolKind::Movement if symbol.listen_handler => {}
                    SymbolKind::Movement => {
                        if !self.declared_at_top(id) {
                            self.report_fire_not_top_level(&call.callee, call.span);
                        }
                        self.check_fire_arguments(call, id, scope);
                    }
                    // Its own diagnostic is the import's.
                    SymbolKind::FileImport => {}
                    SymbolKind::Adapter | SymbolKind::Credential | SymbolKind::Plugin | SymbolKind::Binding | SymbolKind::Instance | SymbolKind::Param | SymbolKind::Shape | SymbolKind::Alias | SymbolKind::Type => {
                        self.report_fire_not_function(&call.callee, call.span);
                    }
                }
            }
            // A built-in, or a module nothing imported: no function of this file.
            Resolution::Unknown if crate::families::names::is_builtin_name(&call.callee) || is_language_word(&call.callee) || self.catalog.adapter(&call.callee).is_some() || self.catalog.plugin(&call.callee).is_some() => {
                self.report_fire_not_function(&call.callee, call.span)
            }
            // Reported where the call was checked.
            Resolution::Unknown | Resolution::Pending | Resolution::Escaped { .. } => {}
        }
    }

    /// When the check notes this fire (crate::fires_fit): the function it
    /// names, the file that declares it, and what it hands each of the
    /// function's parameters, in the order they are declared (a run is
    /// started on its arguments in that order). Noted in the walk that
    /// reports, once.
    fn note_fire(&mut self, fire: &FireStatement, scope: ScopeId, handed: Vec<Option<crate::families::arg_fit::Handed>>) {
        let file = self.current_file();
        if self.type_only != 0 || !self.fires.as_ref().is_some_and(|fires| fires.asks(&file, fire.span)) {
            return;
        }
        let call = &fire.call;
        let fired = match self.scopes.resolve(scope, &call.callee) {
            Resolution::Found(id) if self.scopes.symbol(id).kind == SymbolKind::Movement && !self.scopes.symbol(id).listen_handler => {
                let target = match self.scopes.symbol(id).imported_name.is_some() {
                    // A file's own functions are its own; any other's are imported.
                    false => Some(crate::fires_fit::FiredTarget { file: file.clone(), function: call.callee.clone(), imported: false }),
                    true => self.imports.link().and_then(|link| {
                        let imports = match &file {
                            None => &link.imports,
                            Some(path) => &link.files.get(path)?.imports,
                        };
                        let export = imports.get(&call.callee).filter(|export| export.is_movement)?;
                        Some(crate::fires_fit::FiredTarget { file: Some(export.file.clone()), function: export.name.clone(), imported: true })
                    }),
                };
                target.map(|target| {
                    let params = self.movement_declared_params(id);
                    let in_order = params.map(|params| {
                        let bound = |index: usize, arg: &CallArg| arg.name().map(str::to_string).or_else(|| params.get(index).map(|p| p.name.clone()));
                        params
                            .iter()
                            .map(|param| call.args.iter().enumerate().position(|(index, arg)| bound(index, arg).as_deref() == Some(param.name.as_str())).and_then(|at| handed.get(at).cloned().flatten()))
                            .collect()
                    });
                    crate::fires_fit::NotedFire { target, handed: in_order }
                })
            }
            _ => None,
        };
        if let Some(fires) = self.fires.as_mut() {
            fires.note(&file, fire.span, fired);
        }
    }

    /// Whether movement `id` is declared at the top of its own file — the
    /// firing file's or the library's it was imported from.
    fn declared_at_top(&self, id: SymbolId) -> bool {
        self.movement_declaration(id).is_some_and(|(_, declared_in)| self.scopes.scope(declared_in).parent.is_none())
    }

    /// A run starts on values: no argument may be code, whether written in
    /// place, held by a name, or a function named as a value.
    fn check_fire_arguments(&mut self, call: &CallStatement, id: SymbolId, scope: ScopeId) {
        let params = self.movement_declared_params(id);
        for (index, arg) in call.args.iter().enumerate() {
            let param = params.as_ref().and_then(|params| {
                let name = arg.name().or_else(|| params.get(index).map(|p| p.name.as_str()))?;
                params.iter().find(|p| p.name == name)
            });
            let takes_code = param.and_then(|p| p.plane.field.as_ref()).is_some_and(closure_of_value);
            let carries_code = match arg {
                CallArg::Closure { .. } => true,
                CallArg::Expr { expr, .. } => {
                    let written = expr.raw.trim();
                    crate::slots::is_bare_ident(written)
                        && matches!(self.scopes.resolve(scope, written), Resolution::Found(held) if self.scopes.symbol(held).is_closure || self.scopes.symbol(held).kind == SymbolKind::Movement)
                }
                CallArg::Write { .. } | CallArg::Node { .. } | CallArg::Call { .. } | CallArg::Type { .. } => false,
            };
            if takes_code || carries_code {
                self.report(
                    codes::FIRE_CLOSURE_ARG,
                    format!(
                        "'fire {}' starts a new run, and a run starts on values — a function cannot be handed across. Pass what the function needs as values, or call '{}' where the function is in hand",
                        call.callee, call.callee
                    ),
                    call_arg_span(arg),
                );
            }
        }
    }

    fn report_fire_not_function(&mut self, name: &str, span: Span) {
        self.report(
            codes::FIRE_NOT_FUNCTION,
            format!("'fire {name}' needs a function declared with `function`, and '{name}' is not one — declare `function {name}(…) {{ … }}` and fire that, or call '{name}' here without 'fire'"),
            span,
        );
    }

    fn report_fire_outside_function(&mut self, name: &str, span: Span) {
        self.report(
            codes::FIRE_OUTSIDE_FUNCTION,
            format!("'fire {name}' starts a run from inside a function, and here it is at the top of the file, where no run reaches it — put it in the function that should start the run"),
            span,
        );
    }

    fn report_fire_not_top_level(&mut self, name: &str, span: Span) {
        self.report(
            codes::FIRE_NOT_TOP_LEVEL,
            format!("'fire {name}' starts a run of a function by name, and '{name}' is declared inside another body, where a new run cannot find it — move `function {name}(…)` to the top of the file"),
            span,
        );
    }

    /// What a movement declares, against its symbol, for its calls.
    pub fn note_movement_params(&mut self, movement: &MovementDeclaration, scope: ScopeId) {
        if let Some(id) = self.scopes.scope(scope).symbols.get(&movement.name).copied()
            && self.scopes.symbol(id).kind == SymbolKind::Movement
        {
            self.register_movement(id, movement, scope);
            let returns = movement.return_type.is_some() || crate::families::closures::body_returns(&movement.body);
            self.function_returns.insert(id, returns);
            self.note_ends_without_value(id, &movement.body, movement.span);
        }
    }

    /// `checkCall`: a function's call — its callee, its arity, and its
    /// arguments against the parameters they bind.
    pub fn check_call(&mut self, call: &CallStatement, scope: ScopeId) -> crate::types::position::ReturnShape {
        self.check_call_as(call, scope, Reach::Called).0
    }

    /// `check_call`, and what each argument hands over when the check notes
    /// fires.
    fn check_call_as(&mut self, call: &CallStatement, scope: ScopeId, reach: Reach) -> (crate::types::position::ReturnShape, Vec<Option<crate::families::arg_fit::Handed>>) {
        let mut takes = Takes::default();
        let mut value = crate::types::position::ReturnShape::default();
        let callee = call.callee.clone();
        let resolution = self.scopes.resolve(scope, &callee);
        let recorded_row = self.recording().then(|| self.callee_row(&callee, scope));
        let unknown_member = matches!(resolution, Resolution::Unknown).then(|| self.unknown_package_member(&call.callee)).flatten();
        if let Some(message) = unknown_member {
            self.report(codes::V5_UNKNOWN_MEMBER, message, call.span);
        } else if matches!(resolution, Resolution::Found(_)) || !(crate::families::names::is_builtin_name(&call.callee) || (matches!(reach, Reach::Fired) && is_language_word(&call.callee))) {
            // A built-in's call is read as one (`readOneCall`); a fire of a
            // language word is refused by `check_fire`, not as an unknown name.
            match resolution {
                Resolution::Found(id) => (takes, value) = self.check_callee(call, id, scope, reach),
                Resolution::Unknown if self.catalog.adapter(&callee).is_none() && self.catalog.plugin(&callee).is_none() => {
                    let message = self.unknown_function_message(&call.callee, scope, None);
                    self.report(codes::FUNCTION_UNKNOWN, message, call.span);
                }
                failure => self.report_resolution_failure(&callee, call.span, failure),
            }
        }
        self.note_arg_order(&call.args, takes.params.as_deref());
        if let Some(row) = recorded_row {
            let is_movement = matches!(row, crate::story::CalleeRow::Movement(_));
            let arg_params = takes.params.as_ref().map(|params| call.args.iter().enumerate().map(|(index, arg)| arg.name().map(str::to_string).or_else(|| params.get(index).map(|p| p.name.clone()))).collect());
            let what = match reach {
                Reach::Called => crate::story::What::Call { binding: None, callee: callee.clone(), is_movement, arg_params, row },
                Reach::Fired => crate::story::What::Fire { callee: callee.clone(), arg_params },
            };
            self.record_node(call.span, scope, what);
        }
        // At a resume the text checked is the run's own, older one, and a
        // fire starts a run of the function as the CURRENT text declares it,
        // which judges the values when the fire runs (and part 3's report
        // ahead of it). The old declaration is the wrong judge either way:
        // its parameters bind nothing here. The arguments are still checked
        // in their own right, and what they hand over is still noted.
        let judged_by_old = matches!(reach, Reach::Fired) && self.resume.is_some();
        let params = if judged_by_old || takes.by_position { None } else { takes.params };
        self.check_argument_bindings(&call.callee, &call.args, params.as_deref(), call.span, false);
        let to = crate::families::arg_fit::ArgsTo { callee: &call.callee, params: params.as_deref(), wire: takes.wire };
        let handed = self.check_call_args(&to, &call.args, scope);
        (value, handed)
    }

    /// A call written with named arguments: the order of the parameters, for
    /// the parser's finding's fix (`typed_spelling::positional`).
    pub(crate) fn note_arg_order(&mut self, args: &[CallArg], params: Option<&[ClosureParam]>) {
        if let (Some(params), Some(first)) = (params, args.first())
            && first.name().is_some()
        {
            let at = call_arg_span(first).start;
            self.named_orders.insert((at.line, at.col), crate::families::typed_spelling::ArgOrder::of(params));
        }
    }

    /// `checkCallbackNamed`'s arguments: bound partially, as the rest are
    /// what the callback is fired with, and each held to its parameter.
    pub fn check_callback_arguments(&mut self, movement: &str, args: &[CallArg], span: Span, scope: ScopeId) {
        let callee = movement.to_string();
        let params = match self.scopes.resolve(scope, &callee) {
            Resolution::Found(id) if self.scopes.symbol(id).kind == SymbolKind::Movement => self.movement_declared_params(id),
            _ => None,
        };
        self.check_argument_bindings(movement, args, params.as_deref(), span, true);
        let to = crate::families::arg_fit::ArgsTo { callee: movement, params: params.as_deref(), wire: false };
        self.check_call_args(&to, args, scope);
    }

    /// The closure a callable name holds, as its signature says.
    pub fn called_closure(&self, id: SymbolId) -> Option<crate::types::position::ClosureType> {
        let symbol = self.scopes.symbol(id);
        if !self.calls_closure(symbol) {
            return None;
        }
        match (&symbol.types.pos, &symbol.types.field) {
            (Some(Position::Closure(c)), _) => Some(c.clone()),
            // A closure is a value like any other, so a name
            // whose value is one, or one of several, is called as TypeScript
            // calls `f: (() => A) | (() => B)`.
            (None, Some(ty)) => closures_of_value(ty).map(|closures| crate::types::position::one_of_closures(&closures)),
            _ => None,
        }
    }

    /// `functionAsValue`: a function declared with a name, read as a value,
    /// is a closure like any other, as a TypeScript function
    /// declaration is — its parameters and what calling it returns. One type
    /// per declaration once its body is known; while that body is still
    /// being walked, the type is worked out afresh at each read. A plugin is
    /// a function whose body a module provides: its value is its signature.
    pub fn function_as_value(&mut self, id: SymbolId) -> Option<crate::types::position::ClosureType> {
        if let Some(known) = self.function_values.get(&id) {
            return Some(known.clone());
        }
        match self.scopes.symbol(id).kind {
            SymbolKind::Movement => {}
            SymbolKind::Plugin => {
                let name = self.scopes.symbol(id).name.clone();
                let closure = self.plugin_function(id, &name)?;
                self.function_values.insert(id, closure.clone());
                return Some(closure);
            }
            _ => return None,
        }
        let params = self.movement_declared_params(id).unwrap_or_default();
        let returns = self.movement_return(id);
        let closure = crate::types::position::ClosureType::new("a closure", params, returns, self.function_written_at(id).map_or(crate::types::position::ClosureOrigin::Typed, crate::types::position::ClosureOrigin::Written));
        if self.inference.inferred.get(&self.declared_id(id)) != Some(&false) {
            self.function_values.insert(id, closure.clone());
        }
        Some(closure)
    }

    /// The function declared with a name whose value is written at `at`;
    /// `None` for a closure written in place.
    fn function_declared_at(&self, at: &crate::types::position::WrittenAt) -> Option<SymbolId> {
        self.inference.declarations.keys().copied().find(|id| self.function_written_at(*id).as_ref() == Some(at))
    }

    /// What a closure written in place at `at` does, as the name it was first
    /// bound to holds it; nothing where none holds it.
    fn closure_row_written_at(&self, at: &crate::types::position::WrittenAt) -> crate::families::flow::EffectRow {
        let written_there = |id: &SymbolId| matches!(&self.scopes.symbol(*id).types.pos, Some(Position::Closure(closure)) if closure.origin.written_at() == Some(at));
        self.effects.closures.iter().find(|(id, _)| written_there(id)).map(|(_, row)| *row).unwrap_or_default()
    }

    /// Where function `id` is written: at its declaration, in the file that
    /// declares it, which for an imported name is its library's. `None` for
    /// an imported name whose library declaration is not known.
    fn function_written_at(&self, id: SymbolId) -> Option<crate::types::position::WrittenAt> {
        let declared = self.declared_id(id);
        let file = if declared != id {
            self.declared_file(declared)?
        } else if self.scopes.symbol(id).imported_name.is_some() {
            return None;
        } else {
            self.current_file()
        };
        Some(crate::types::position::WrittenAt { file: file.map(std::rc::Rc::from), span: self.scopes.symbol(declared).span })
    }

    /// Types each function among `names` the typing about to run reads as a
    /// value, at `span`; each name that holds something callable counts in
    /// the story's rows as a call (crate::story::What::Reached).
    pub fn type_function_values<'n>(&mut self, names: impl IntoIterator<Item = &'n str>, span: Span, scope: ScopeId) {
        for name in names {
            self.record_callable_named(name, span, scope);
            if let Resolution::Found(id) = self.scopes.resolve(scope, name) {
                self.function_as_value(id);
            }
        }
    }

    /// The function a movement's parameter belongs to, for its need cell.
    pub fn movement_param_of(&self, name: &str, scope: ScopeId) -> crate::binding_types::ParamOf {
        let id = self.scopes.scope(scope).symbols.get(name).copied();
        let owner = id.map(|id| crate::binding_types::NeedOwner::Function(self.declared_id(id)));
        crate::binding_types::ParamOf { owner, function: name.to_string() }
    }

    /// A movement's declaration and the scope it is declared in.
    pub fn movement_declaration(&self, id: SymbolId) -> Option<(Rc<MovementDeclaration>, ScopeId)> {
        self.inference.declarations.get(&self.declared_id(id)).map(|(m, scope)| (m.clone(), *scope))
    }

    /// The callee a call resolved to: the parameters its arguments bind, when
    /// known, and what the call hands back.
    fn check_callee(&mut self, call: &CallStatement, id: crate::scope::SymbolId, scope: ScopeId, reach: Reach) -> (Takes, ReturnShape) {
        let callee = self.scopes.symbol(id).clone();
        if callee.listen_handler {
            self.report_listen_handler_called(&call.callee, call.span);
            return (Takes::default(), crate::families::returns::unknown_return());
        }
        if callee.kind == SymbolKind::Movement {
            // A fired run is the host's to start: the caller neither waits on
            // it nor does what it does.
            match reach {
                Reach::Called => {
                    if let Some(holder) = self.holder_of(id) {
                        self.note_hang_call(holder, call.span, crate::families::flow::spell_call(call));
                    }
                    self.call_movement(id);
                }
                Reach::Fired => self.reach_movement(id),
            }
            let params = self.movement_declared_params(id);
            // A fire at a resume: see `check_call_as`.
            let judged_by_old = matches!(reach, Reach::Fired) && self.resume.is_some();
            let by_position = match &params {
                Some(params) if !judged_by_old => !self.report_call_arity(call, &[params.as_slice()], scope),
                _ => false,
            };
            return (Takes { params, wire: false, by_position }, self.movement_return(id));
        }
        if callee.kind == SymbolKind::Plugin {
            let Some(function) = self.plugin_function(id, &call.callee) else { return (Takes::default(), ReturnShape::default()) };
            if let crate::types::position::ClosureOrigin::Plugin { effects: Some(effects), .. } = &function.origin {
                self.absorb_suspend(effects.suspend == Some(true));
            }
            let by_position = !self.report_call_arity(call, &[function.params.as_slice()], scope);
            return (Takes { params: Some(function.params), wire: true, by_position }, function.returns);
        }
        if self.calls_closure(&callee) {
            self.note_self_call(id, call.span);
            if let Some(holder) = self.holder_of(id) {
                self.note_hang_call(holder, call.span, crate::families::flow::spell_call(call));
            }
            let row = self.closure_row(id);
            self.absorb(row);
            let Some(closure) = self.called_closure(id) else { return (Takes::default(), ReturnShape::default()) };
            // A function held in a name does what its own call does: a plugin
            // what it declares, a function declared with a name what its body does.
            for candidate in closure.candidates() {
                match &candidate.origin {
                    crate::types::position::ClosureOrigin::Plugin { effects: Some(effects), .. } => self.absorb_suspend(effects.suspend == Some(true)),
                    crate::types::position::ClosureOrigin::Written(at) => match self.function_declared_at(at) {
                        Some(function) => {
                            let row = self.movement_row(function);
                            self.absorb(row);
                        }
                        None => {
                            let row = self.closure_row_written_at(at);
                            self.absorb(row);
                        }
                    },
                    crate::types::position::ClosureOrigin::Plugin { effects: None, .. } | crate::types::position::ClosureOrigin::Typed => {}
                }
            }
            let wire = closure.candidates().iter().any(|candidate| candidate.origin.crosses_to_a_module());
            let (params, by_position) = self.closure_call_params(call, &closure, scope);
            return (Takes { params: Some(params), wire, by_position }, closure.returns);
        }
        if let Some(message) = self.not_a_closure_message(&callee, &call.callee) {
            self.report(codes::CALL_NOT_MOVEMENT, message, call.span);
        } else if callee.kind != SymbolKind::FileImport {
            self.report(
                codes::CALL_NOT_MOVEMENT,
                format!("'{}' is {}, not a movement — only movements are called", call.callee, callee.kind.describe()),
                call.span,
            );
        }
        (Takes::default(), ReturnShape::default())
    }

    /// A call's count against each of `candidates`' parameters, reported
    /// where it fits none (`report_arity`), the lone argument read where it
    /// may be one record handed for several parameters. Whether the call's
    /// arguments are still held to the parameters.
    pub(crate) fn report_call_arity(&mut self, call: &CallStatement, candidates: &[&[ClosureParam]], scope: ScopeId) -> bool {
        let given = call.args.len();
        let lone = match (call.args.as_slice(), candidates) {
            ([CallArg::Expr { name: None, expr }], [params]) if !arity_fits(candidates, given) && params.iter().filter(|p| !p.optional).count() > 1 => self.lone_arg_of(expr, scope),
            _ => None,
        };
        let lone = lone.as_ref().map(|(written, ty, members)| crate::families::plugin_calls::LoneArg { written, ty: ty.as_ref(), members: members.as_deref() });
        self.report_arity(&call.callee, candidates, (given, lone.as_ref()), call.span)
    }

    /// The one argument written in `slot`, read and typed where it is written,
    /// with each member's text as written where it is a record literal.
    fn lone_arg_of(&self, slot: &movement_parser::ast::ExprSlot, scope: ScopeId) -> Option<(movement_parser::lowering::expression::Expression, Option<crate::types::field::Ty>, Option<movement_parser::catalog::plugin_signature::MemberTexts>)> {
        let written = self.slot_expression(slot, scope)?;
        let ty = {
            let env = self.typing_env(scope);
            let mut typing = crate::types::Typing::new(&env, slot.span);
            let ty = typing.infer(&written);
            // Reads a type only: the argument is checked where it is written.
            typing.drop_plugin_calls();
            ty
        };
        Some((written, ty, movement_parser::catalog::plugin_signature::record_member_texts(&slot.raw)))
    }

    /// A call of `given` arguments that fits none of `candidates`' counts,
    /// reported (`MOV_CALL_ARITY`); one record handed where several
    /// arguments are taken by position is told so at the message's tail
    /// (`record_for_positions`), and then is the call's one diagnostic.
    /// Whether the call's arguments are still held to the parameters.
    pub(crate) fn report_arity(&mut self, callee: &str, candidates: &[&[ClosureParam]], (given, lone): (usize, Option<&crate::families::plugin_calls::LoneArg>), span: Span) -> bool {
        if arity_fits(candidates, given) {
            return true;
        }
        let mut arities: Vec<std::ops::RangeInclusive<usize>> = Vec::new();
        for params in candidates {
            let arity = crate::types::position::arity_of(params.iter().map(|p| p.optional));
            if !arities.contains(&arity) {
                arities.push(arity);
            }
        }
        let takes = if let [_] = arities.as_slice() {
            takes_words(candidates[0])
        } else {
            let counts = arities.iter().map(|arity| if arity.start() == arity.end() { arity.start().to_string() } else { format!("{} to {}", arity.start(), arity.end()) });
            format!("may be any of several closures, taking {} arguments", counts.collect::<Vec<_>>().join(" or "))
        };
        let tail = match (candidates, lone) {
            ([params], Some(lone)) => crate::families::plugin_calls::record_for_positions(callee, params, lone),
            _ => None,
        };
        self.report(codes::CALL_ARITY, format!("'{callee}' {takes}, got {given}{}", tail.as_deref().unwrap_or_default()), span);
        tail.is_none()
    }

    /// `closureCallParams`: the parameters a call through a closure value is
    /// held to, its arity checked, and whether the call was told to be
    /// written by position. One of several closures is called as
    /// TypeScript calls a union of function types: every candidate's arity,
    /// and an argument that fits every candidate's parameter.
    fn closure_call_params(&mut self, call: &CallStatement, closure: &ClosureType, scope: ScopeId) -> (Vec<ClosureParam>, bool) {
        let candidates: Vec<ClosureType> = closure.candidates().into_iter().cloned().collect();
        let params: Vec<&[ClosureParam]> = candidates.iter().map(|candidate| candidate.params.as_slice()).collect();
        let by_position = !self.report_call_arity(call, &params, scope);
        let one_count = candidates.iter().map(ClosureType::arity).all(|arity| arity == candidates[0].arity());
        if candidates.len() == 1 || !one_count {
            return (closure.params.clone(), by_position);
        }
        let mut disagreements = Vec::new();
        let held = params_of_candidates(&candidates, |index, first, second| disagreements.push((index, first.clone(), second.clone())));
        for (index, first, second) in disagreements {
            let describe = |param: Option<&ClosureParam>| match param {
                Some(ClosureParam { plane: PlaneType { field: Some(field), .. }, .. }) => spell_type(field),
                Some(ClosureParam { plane: PlaneType { pos: Some(pos), .. }, .. }) => describe_position(pos),
                _ => "anything".to_string(),
            };
            let (a, b) = (first.params.get(index), second.params.get(index));
            let name = |p: Option<&ClosureParam>| p.map_or_else(|| "undefined".to_string(), |p| p.name.clone());
            self.report(
                codes::CALL_ARG_TYPE,
                format!(
                    "'{}' may be any of several closures, and two disagree about argument {}: {} takes {} for '{}', and {} takes {} for '{}'. No argument fits both, so no call fits every closure it may be, as in TypeScript. Give them parameters one argument fits, or call each where it is known",
                    call.callee,
                    index + 1,
                    describe_position(&Position::Closure(first.clone())),
                    describe(a),
                    name(a),
                    describe_position(&Position::Closure(second.clone())),
                    describe(b),
                    name(b),
                ),
                call.span,
            );
        }
        (held, by_position)
    }

    /// `checkArgumentBindings`: named arguments given once, each naming a
    /// parameter, and every parameter supplied.
    pub(crate) fn check_argument_bindings(&mut self, callee: &str, args: &[CallArg], params: Option<&[ClosureParam]>, span: Span, partial: bool) {
        let mut seen: Vec<&str> = Vec::new();
        for arg in args {
            let Some(name) = arg.name() else { continue };
            if seen.contains(&name) {
                self.report(codes::CALL_ARG_DUPLICATE, format!("Duplicate argument '{name}' — each of '{callee}'s parameters is supplied once"), call_arg_span(arg));
            }
            seen.push(name);
        }
        let Some(declared) = params else { return };
        let params: Vec<&str> = declared.iter().map(|p| p.name.as_str()).collect();
        for arg in args {
            if let Some(name) = arg.name()
                && !params.contains(&name)
            {
                let list = if params.is_empty() { "(none)".to_string() } else { params.join(", ") };
                self.report(codes::CALL_ARG_UNKNOWN, format!("'{name}' is not a parameter of '{callee}' — its parameters are: {list}"), call_arg_span(arg));
            }
        }
        if partial {
            return;
        }
        let supplied: Vec<&str> = args.iter().enumerate().filter_map(|(i, arg)| arg.name().or(params.get(i).copied())).collect();
        self.report_missing(callee, declared, &supplied, span);
    }

    /// The arguments of a call handed `given` values by position that none fills.
    pub(crate) fn report_missing_arguments(&mut self, callee: &str, declared: &[ClosureParam], given: usize, span: Span) {
        let supplied: Vec<&str> = declared.iter().take(given).map(|p| p.name.as_str()).collect();
        self.report_missing(callee, declared, &supplied, span);
    }

    /// Each required parameter of `declared` that `supplied` does not name (`MOV_CALL_ARG_MISSING`).
    fn report_missing(&mut self, callee: &str, declared: &[ClosureParam], supplied: &[&str], span: Span) {
        let required: Vec<&str> = declared.iter().filter(|p| !p.optional).map(|p| p.name.as_str()).collect();
        let missing: Vec<&&str> = required.iter().filter(|p| !supplied.contains(p)).collect();
        if !missing.is_empty() {
            let which = if missing.len() == 1 { "the argument" } else { "arguments" };
            let listed = missing.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ");
            let how = format!("pass one argument per parameter, in order: {callee}({})", required.join(", "));
            self.report(codes::CALL_ARG_MISSING, format!("'{callee}' is missing {which} {listed} — {how}"), span);
        }
    }
}

impl Checker<'_> {
    /// A bound block whose body returns nothing.
    pub fn report_block_returns_nothing(&mut self, block: &movement_parser::ast::TraversalBlock, name: Option<&str>) {
        let root = match &block.head.root {
            Some(movement_parser::ast::PathRoot::Name { name }) => crate::families::names::spell_name(name),
            Some(movement_parser::ast::PathRoot::Expression { expr }) => expr.raw.clone(),
            None => String::new(),
        };
        self.report(
            codes::BLOCK_RETURNS_NOTHING,
            format!(
                "this block hands nothing back, so there is nothing to bind — 'return' the value you want out of it (`{} = {root}{} {{ … return <value> }}`), or drop the binding and let it run for its effects",
                name.unwrap_or("names"),
                block.head.hops_raw
            ),
            block.span,
        );
    }
}

impl Checker<'_> {
    /// Whether the function a callee names hands a value back, when the
    /// program shows its body (`calleeReturnKnown`).
    pub fn callee_returns(&self, written: &str, scope: ScopeId) -> Option<bool> {
        let callee = written.to_string();
        let Resolution::Found(id) = self.scopes.resolve(scope, &callee) else { return None };
        let symbol = self.scopes.symbol(id);
        if symbol.kind != SymbolKind::Movement && !self.calls_closure(symbol) {
            return None;
        }
        self.function_returns.get(&id).copied()
    }

    /// A call whose value is bound or used, where its callee returns nothing
    /// on some path: refused, the place named. Whether it was.
    pub fn refuse_call_that_may_return_nothing(&mut self, callee: &str, scope: ScopeId, span: Span) -> bool {
        let Resolution::Found(id) = self.scopes.resolve(scope, &callee.to_string()) else { return false };
        let Some(ends) = self.function_ends_without_value.get(&id).copied() else { return false };
        let place = match ends {
            crate::families::closures::EndsWithoutValue::Branch(at) => format!("the 'if' on line {} has a path with no 'return'", at.start.line),
            crate::families::closures::EndsWithoutValue::End(at) => format!("its body can reach its end on line {} with no 'return'", at.start.line),
        };
        self.report(
            codes::CALL_RETURNS_NOTHING,
            format!("'{callee}' can end without returning a value ({place}), so on that path there is no value to bind. Return a value on that path too, or call '{callee}' as a statement."),
            span,
        );
        true
    }

    /// `pluginWithoutOutput`: a plugin whose manifest declares no output runs
    /// only as a statement, for its effects.
    pub fn plugin_without_output(&self, written: &str, scope: ScopeId) -> bool {
        let callee = written.to_string();
        let Resolution::Found(id) = self.scopes.resolve(scope, &callee) else { return false };
        if self.scopes.symbol(id).kind != SymbolKind::Plugin {
            return false;
        }
        self.plugin_spec_of(id, written).is_some_and(|spec| spec.output.is_none())
    }

    /// A plugin's call whose answer is used, where its declaration names no
    /// output: told what a function's call is, but for adding a 'return',
    /// which its module's author would do, not the caller.
    pub fn report_plugin_hands_back_nothing(&mut self, callee: &str, span: Span) {
        self.report_returns_nothing(callee, span, "Call it as a statement.");
    }

    /// `reportCallReturnsNothing`.
    pub fn report_call_returns_nothing(&mut self, callee: &str, span: Span) {
        self.report_returns_nothing(callee, span, &format!("Add a 'return' to '{callee}', or call it as a statement."));
    }

    fn report_returns_nothing(&mut self, callee: &str, span: Span, remedy: &str) {
        self.report(codes::CALL_RETURNS_NOTHING, format!("'{callee}' returns nothing, so there is no value to bind — a call's value is what it returns. {remedy}"), span);
    }

    /// `reportParamNeedsType`.
    pub fn report_param_needs_type(&mut self, name: &str, span: Span, what: &str) {
        self.report(
            codes::PARAM_NEEDS_TYPE,
            format!("'{name}' needs a type — {what} declares what it accepts, so a caller can be checked against it: write '{name}: <text>' (or whatever it takes). A parameter goes untyped only where the caller supplies the type, which is the function a collection op is given."),
            span,
        );
    }
}

impl Checker<'_> {
    /// `callInConstructPosition`: `name(arg: …)` is one surface form, and a
    /// function's name there is a call, not a construction.
    pub fn call_in_construct_position(&self, construct: &movement_parser::ast::ConstructionCall, scope: ScopeId) -> Option<CallStatement> {
        // `connect x` names an adapter, whatever else `x` names.
        if construct.connect {
            return None;
        }
        let callee = construct.callee.clone();
        let Resolution::Found(id) = self.scopes.resolve(scope, &callee) else { return None };
        let symbol = self.scopes.symbol(id);
        let value = matches!(symbol.kind, SymbolKind::Binding | SymbolKind::Param);
        if !matches!(symbol.kind, SymbolKind::Movement | SymbolKind::Plugin) && !value && !self.calls_closure(symbol) {
            return None;
        }
        Some(CallStatement {
            callee: construct.callee.clone(),
            args: construct.args.iter().map(|a| CallArg::Expr { name: Some(a.name.clone()), expr: a.value.clone() }).collect(),
            expression: None,
            span: construct.span,
        })
    }

    /// A construction handed back (`return crm(…)`): an instance is not a value.
    pub fn report_construction_returned(&mut self, construct: &movement_parser::ast::ConstructionCall, span: Span) {
        self.report(
            codes::RETURN_NOT_A_VALUE,
            format!(
                "'connect {}' constructs an instance, and an instance is not a value to hand back — its schema belongs to the credential it was built with. Construct it in the movement that uses it.",
                construct.callee
            ),
            span,
        );
    }
}

/// One strongly connected component of the call graph: movements that can
/// each reach the others (`CallCycle`, call_cycles.ts).
struct CallCycle {
    members: Vec<SymbolId>,
    /// Each walked member's own body's flag, calls into the component left out.
    rows: Vec<(SymbolId, EffectRow)>,
    closed: bool,
    /// The stack depth of the member entered first: the component closes
    /// when that walk finishes.
    root_depth: usize,
    /// The first loop found, by name (`even → odd → even`), for messages.
    chain: Vec<String>,
}

impl CallCycle {
    /// `chainFrom`: the loop rotated to start and end at `name`.
    fn chain_from(&self, name: &str) -> Vec<String> {
        let ring = &self.chain[..self.chain.len().saturating_sub(1)];
        let Some(at) = ring.iter().position(|n| n == name) else { return self.chain.clone() };
        let mut rotated: Vec<String> = ring[at..].iter().chain(ring[..at].iter()).cloned().collect();
        rotated.push(name.to_string());
        rotated
    }
}

/// What a movement's body hands back and whether it may wait, learned by
/// walking it type-only when a call reaches it (`inferMovement`), and the
/// stack of bodies being so walked, where call cycles are found
/// (`InferenceStack`: Tarjan's algorithm run on the checker's own recursion).
#[derive(Default)]
pub struct Inference {
    declarations: HashMap<SymbolId, (Rc<MovementDeclaration>, ScopeId)>,
    /// Started (false) or finished (true).
    inferred: HashMap<SymbolId, bool>,
    /// What each movement's body may do, once known.
    rows: HashMap<SymbolId, EffectRow>,
    /// What each movement's body hands back, once walked.
    returned: HashMap<SymbolId, ReturnShape>,
    /// An imported movement stands for the library's declaration: its
    /// body is walked once, and every call shares what was learned.
    adopted: HashMap<SymbolId, SymbolId>,
    walking: HashMap<SymbolId, usize>,
    cycle_of: HashMap<SymbolId, usize>,
    cycles: Vec<CallCycle>,
    stack: Vec<SymbolId>,
}

impl Checker<'_> {
    /// A movement declaration, kept so a call above it can walk its body.
    pub fn register_movement(&mut self, id: SymbolId, movement: &MovementDeclaration, scope: ScopeId) {
        self.inference.declarations.entry(id).or_insert_with(|| (Rc::new(movement.clone()), scope));
        self.note_declared_file(id);
    }

    /// An imported movement's symbol is the library's for inference.
    pub fn adopt_movement(&mut self, local: SymbolId, library: SymbolId) {
        if self.inference.declarations.contains_key(&library) {
            self.inference.adopted.insert(local, library);
        }
    }

    /// The symbol a movement's declaration is filed under.
    pub(crate) fn declared_id(&self, id: SymbolId) -> SymbolId {
        self.inference.adopted.get(&id).copied().unwrap_or(id)
    }

    /// What the movement's body was found to hand back, once walked.
    pub fn movement_inferred_return(&self, id: SymbolId) -> Option<ReturnShape> {
        self.inference.returned.get(&self.declared_id(id)).cloned()
    }

    /// A call reaches movement `id`: what it returns is inferred from its
    /// body unless declared (the declaration is the answer), and what it does
    /// is the caller's.
    pub fn call_movement(&mut self, id: SymbolId) {
        let id = self.declared_id(id);
        self.reach_movement(id);
        let row = self.movement_row(id);
        self.absorb(row);
    }

    /// Something names movement `id`: what it returns is inferred from its
    /// body unless declared.
    fn reach_movement(&mut self, id: SymbolId) {
        let id = self.declared_id(id);
        let declared = self.inference.declarations.get(&id).is_some_and(|(m, _)| m.return_type.is_some());
        if !declared {
            self.infer_movement(id);
        }
    }

    /// Whether movement `id` may wait, as the walk settled it.
    pub(crate) fn suspends(&self, id: SymbolId) -> bool {
        self.inference.rows.get(&self.declared_id(id)).is_some_and(|row| row.suspends)
    }

    /// `movementEffects`.
    pub fn movement_row(&mut self, id: SymbolId) -> EffectRow {
        let id = self.declared_id(id);
        if !self.inference.declarations.contains_key(&id) {
            return EffectRow::default();
        }
        if self.reaches(id) {
            return EffectRow::default();
        }
        if let Some(known) = self.inference.rows.get(&id) {
            return *known;
        }
        if !self.inference.inferred.contains_key(&id) {
            self.infer_movement(id);
        }
        if self.reaches(id) {
            return EffectRow::default();
        }
        self.inference.rows.get(&id).copied().unwrap_or_default()
    }

    /// `inferMovement`: walks the body type-only, reporting nothing.
    pub fn infer_movement(&mut self, id: SymbolId) {
        let id = self.declared_id(id);
        match self.inference.inferred.get(&id) {
            Some(true) => return,
            Some(false) => {
                self.reaches(id);
                return;
            }
            None => {}
        }
        let Some((movement, declared_in)) = self.inference.declarations.get(&id).cloned() else { return };
        self.inference.inferred.insert(id, false);
        let body = self.scopes.open(Some(declared_in));
        self.type_only += 1;
        self.enter_declared_file(id);
        for param in &movement.params {
            let is_closure = matches!(&param.type_, Some(movement_parser::ast::ParamTypeRef::Value(movement_parser::ast::ValueType::Closure { .. })));
            self.declare_param(body, &param.name, param.span, is_closure);
            if param.type_.is_some() {
                let of = crate::binding_types::ParamOf { owner: Some(crate::binding_types::NeedOwner::Function(id)), function: movement.name.clone() };
                self.type_param(body, param, declared_in, &of);
            }
        }
        let what = format!("'{}'", movement.name);
        self.enter_inference(id);
        self.open_effect_frame();
        let walked = self.check_body(&movement.body, body, what);
        let row = self.close_effect_frame();
        self.leave_inference(id, row);
        self.leave_declared_file();
        self.type_only -= 1;
        // A node the body builds is labelled by whose value it is, which is
        // the useful text at a call site; nothing else about its type changes.
        let mut returned = walked.value;
        // A parameter handed back is the caller's record again: what this
        // body needs of it was said at the call that handed it over.
        returned.plane.pos = returned.plane.pos.map(|pos| Box::new(crate::types::position::without_parameter(*pos)));
        returned.plane.field = returned.plane.field.map(crate::types::position::without_parameter_cells);
        returned.may_hold = returned.may_hold.map(crate::types::position::without_parameter_cells);
        if let Some(Position::Local(local)) = returned.plane.pos.as_deref_mut() {
            local.label = format!("the value of '{}'", movement.name);
        }
        // Reported where the movement is declared.
        self.within_type_limit(&movement.name, &mut returned.plane.field, &mut returned.may_hold, None);
        self.inference.returned.insert(id, returned);
        self.inference.inferred.insert(id, true);
    }

    /// `recordMovementRow`: the row filed on the declaration, unless the
    /// movement is in a call cycle, whose members share the cycle's.
    pub fn record_movement_row(&mut self, id: SymbolId, row: EffectRow) {
        if !self.inference.cycle_of.contains_key(&id) {
            self.inference.rows.insert(id, row);
        }
    }

    /// `checkMovement`'s cycle half: a movement in a call cycle declares
    /// what it returns, unless its body returns nothing.
    pub fn report_movement_cycle(&mut self, id: SymbolId, movement: &MovementDeclaration, returns: bool) {
        let Some(cycle) = self.inference.cycle_of.get(&id).copied() else { return };
        if movement.return_type.is_some() || !returns {
            return;
        }
        let chain = self.inference.cycles[cycle].chain_from(&movement.name);
        let chain: Vec<&str> = chain.iter().map(String::as_str).collect();
        self.report(
            codes::RECURSIVE_RETURN_TYPE,
            crate::families::closures::recursive_return_type_message(&movement.name, &chain, &format!("function {}(…): <number> {{ … }}", movement.name)),
            Span { start: movement.span.start, end: movement.span.start },
        );
    }

    fn enter_inference(&mut self, id: SymbolId) {
        self.inference.walking.insert(id, self.inference.stack.len());
        self.inference.stack.push(id);
    }

    /// `reaches`: true when reaching `target` closes a loop — it is still
    /// being walked, or belongs to a component still open — and then every
    /// body on the stack from the component's first member up is in it.
    fn reaches(&mut self, target: SymbolId) -> bool {
        let open = self.inference.cycle_of.get(&target).copied().filter(|c| !self.inference.cycles[*c].closed);
        let walking = self.inference.walking.get(&target).copied();
        if walking.is_none() && open.is_none() {
            return false;
        }
        let root_depth = walking.unwrap_or(usize::MAX).min(open.map_or(usize::MAX, |c| self.inference.cycles[c].root_depth));
        let cycle = match open {
            Some(cycle) => cycle,
            None => {
                let from = walking.unwrap_or(root_depth);
                let mut chain: Vec<String> = self.inference.stack[from..].iter().map(|m| self.scopes.symbol(*m).name.clone()).collect();
                chain.push(self.scopes.symbol(target).name.clone());
                self.inference.cycles.push(CallCycle { members: Vec::new(), rows: Vec::new(), closed: false, root_depth, chain });
                self.inference.cycles.len() - 1
            }
        };
        let cycle_root = &mut self.inference.cycles[cycle].root_depth;
        *cycle_root = (*cycle_root).min(root_depth);
        for depth in root_depth..self.inference.stack.len() {
            let member = self.inference.stack[depth];
            self.join_cycle(cycle, member);
        }
        self.join_cycle(cycle, target);
        true
    }

    fn join_cycle(&mut self, cycle: usize, member: SymbolId) {
        let other = self.inference.cycle_of.get(&member).copied();
        if other == Some(cycle) {
            return;
        }
        // Two loops that share a function are one component.
        if let Some(other) = other
            && !self.inference.cycles[other].closed
        {
            let merged = std::mem::take(&mut self.inference.cycles[other].members);
            let rows = std::mem::take(&mut self.inference.cycles[other].rows);
            let other_root = self.inference.cycles[other].root_depth;
            let target = &mut self.inference.cycles[cycle];
            target.root_depth = target.root_depth.min(other_root);
            for each in merged {
                if !target.members.contains(&each) {
                    target.members.push(each);
                }
                self.inference.cycle_of.insert(each, cycle);
            }
            self.inference.cycles[cycle].rows.extend(rows);
        }
        self.inference.cycle_of.insert(member, cycle);
        if !self.inference.cycles[cycle].members.contains(&member) {
            self.inference.cycles[cycle].members.push(member);
        }
    }

    /// `leave`: outside any component the row is the movement's; inside one
    /// it waits for the component to close, when every member gets the union.
    fn leave_inference(&mut self, id: SymbolId, row: EffectRow) {
        let depth = self.inference.walking.remove(&id);
        self.inference.stack.pop();
        let cycle = self.inference.cycle_of.get(&id).copied();
        let Some(cycle) = cycle.filter(|c| !self.inference.cycles[*c].closed) else {
            self.inference.rows.insert(id, row);
            return;
        };
        self.inference.cycles[cycle].rows.push((id, row));
        if depth != Some(self.inference.cycles[cycle].root_depth) {
            return;
        }
        let shared = self.inference.cycles[cycle].rows.iter().fold(EffectRow::default(), |shared, (_, row)| shared.with(*row));
        for member in self.inference.cycles[cycle].members.clone() {
            self.inference.rows.insert(member, shared);
        }
        self.inference.cycles[cycle].closed = true;
    }
}

/// `paramTakesAll`: does every argument `narrow` takes fit `wide` too? An
/// untyped parameter takes anything; a value and a record parameter share no
/// argument.
fn param_takes_all(narrow: &PlaneType, wide: &PlaneType) -> bool {
    match (narrow, wide) {
        (_, PlaneType { field: None, pos: None }) => true,
        (PlaneType { field: Some(n), .. }, PlaneType { field: Some(w), .. }) => crate::types::field::field_assignable(n, w),
        (PlaneType { pos: Some(n), .. }, PlaneType { pos: Some(w), .. }) => crate::types::position::positions_match(n, w) != Some(false),
        _ => false,
    }
}

/// `paramsOfCandidates`: the parameters a call of one of several closures is
/// held to — TypeScript's rule for a union of function types. Each place
/// takes the candidate parameter every other one takes too; where none is
/// that narrow, `disagree` names two candidates and the place is left untyped.
fn params_of_candidates(candidates: &[ClosureType], mut disagree: impl FnMut(usize, &ClosureType, &ClosureType)) -> Vec<ClosureParam> {
    let Some(first) = candidates.first() else { return Vec::new() };
    let untyped = PlaneType::default();
    first
        .params
        .iter()
        .enumerate()
        .map(|(index, own)| {
            let at: Vec<Option<&ClosureParam>> = candidates.iter().map(|c| c.params.get(index)).collect();
            let narrowest = at.iter().flatten().find(|param| at.iter().all(|other| other.is_none_or(|other| param_takes_all(&param.plane, &other.plane))));
            if let Some(narrowest) = narrowest {
                return (*narrowest).clone();
            }
            let plane_at = |i: usize| at[i].map_or(&untyped, |p| &p.plane);
            let first_off = (1..candidates.len()).find(|&i| !param_takes_all(&own.plane, plane_at(i)) && !param_takes_all(plane_at(i), &own.plane));
            disagree(index, first, &candidates[first_off.unwrap_or(1)]);
            ClosureParam { plane: PlaneType::default(), written: None, ..own.clone() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use movement_parser::catalog::types::CatalogSnapshot;

    /// The arity check alone, where no typed rewrite has read the call:
    /// `Number.round(n, 2)` is a call of the wrong number of arguments, never
    /// silence. Where the typed rewrites read it, their refusal replaces this.
    #[test]
    fn a_round_with_places_no_typed_rewrite_read_is_an_arity_error() {
        let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
        let options = crate::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::host::native::NativeZones };
        let mut checker = Checker::new(&catalog, &options, false);
        let scope = checker.scopes.open(None);
        let span = Span { start: Loc { line: 1, col: 1 }, end: Loc { line: 1, col: 19 } };
        let slot = ExprSlot::plain("Number.round(1, 2)".into(), span);
        let tree = movement_parser::expr::parse_expression(&slot.raw).unwrap();
        checker.visit_expression_tree(&tree, Within::default(), (TreeAt::Slot(&slot), None), scope);
        let found: Vec<(&str, &str)> = checker.diagnostics.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, codes::BUILTIN_ARGS);
        // Spelled in the program's spelling (`'Number.round' takes …`) once
        // the check's diagnostics are settled.
        assert!(found[0].1.starts_with("'ROUND' takes 1 argument, got 2"), "{found:?}");
    }
}
