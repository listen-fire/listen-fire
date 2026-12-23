//! The namespace functions chosen by what a value IS
//! (plans/naming-rethink-2026-10-14/5_design.md §2.2): a list's length is
//! `count(xs)`, text's `Text.length(t)`; a list holds a value by
//! `List.includes(xs, v)`, text by `Text.includes(t, v)`; a list's presence
//! is `count(xs) > 0`, a value's `x != null`. The spelling rewrite
//! (movement_parser::surface) cannot see a type, so its fix for an old
//! spelling is the one whose tree is the old one's (`Text.length`,
//! `Text.includes`, `!= null`); here the checker, which can, rewrites that fix
//! where the operand is a list, and refuses a current-spelling call given the wrong kind.
//! The TypeScript twin is lf-platform's packages/legacy-lang/checker/typed_spelling.ts.

use movement_parser::ast::Span;
use movement_parser::tree::{At, BinaryOp, MExpr, Spelled};
use movement_parser::util::utf16::Utf16;

use indexmap::IndexMap;

use crate::checker::Checker;
use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::families::members::Conversion;
use crate::families::calls::{Callee, TreeAt, expression_children};
use crate::scope::ScopeId;
use crate::types::Typing;
use crate::families::members::{MemberKind, Members, OneValue};
use movement_parser::surface::table::MemberType;
use crate::types::field::{Ty, strip_absent};
use movement_parser::surface::canonical::SortArguments;
use movement_parser::surface::table::{Now, Reads, Retirement, Successor};
use crate::families::members::{WrittenKey, WrittenSort};

#[derive(Clone, PartialEq, Eq)]
pub enum ValueKind {
    /// A list, and what its members are (families::members).
    List(Members),
    Text,
    /// A number that is never absent.
    Number,
    /// One value, as a function named for one type reads it
    /// (`Reading::One`).
    One(OneValue),
    /// A list joined into text (`Reading::JoinedMembers`), or written into
    /// it (`Reading::Part`): its members, and whether the list itself may be
    /// absent, which `map` refuses at run time where a join answered empty
    /// text; whether it comes back in no particular order (an unordered
    /// walk read), which `Text.join` refuses (MOV_FOLD_NEEDS_ORDER); and
    /// whether interpolation writes each member as it is (`"${x}"`): no
    /// member is, or may be, a list, nor what the text rule refuses; and
    /// whether the list is a field read off a walk that holds many records,
    /// so each member is one record's field (`over_records`).
    Joined { members: Members, may_be_absent: bool, in_no_order: bool, each_interpolated: bool, over_records: bool },
    /// A part of a text that may be a list, and may be another value (a
    /// union with a list arm, `field::may_be_list`), as a message spells
    /// its type.
    MayBeList(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The parser's MOV_V5_SPELLING finding at `at` takes this message and
    /// fix; where the parser has none (a current spelling), it says nothing.
    Respell,
    /// A current-spelling call given the wrong kind of value.
    Misuse,
    /// A retired call that another rule refuses for what it is given, as
    /// every function given that value is (a JSON value, MOV_JSON_OPAQUE):
    /// the parser's finding at `at` is withdrawn, so the call draws one
    /// diagnostic.
    Withdrawn,
    /// A retired membership test inside walk brackets an operand of which is
    /// a field written bare: the walk field finding (its fix the alias read)
    /// is the one diagnostic, so the parser's finding at `at` is withdrawn.
    /// Once that fix is applied the test is judged again as written then.
    Covered,
    /// A current-spelling call in a shape this release refuses, which the
    /// parser reads as written (MOV_V5_SPELLING).
    OldShape,
    /// A list written into text (`list_part`, MOV_TEXT_PART_LIST).
    ListPart,
}

/// `Number.round(x, places)`: 0.16 checked it clean and the run ignored the
/// places. Refused here, where the places' type decides the remedy. The
/// arity check counts it as a call of the wrong number of arguments too; the
/// refusal replaces that diagnostic (`TypedSpelling::replaces_arity_of`).
fn is_round_with_places(builtin: &str, args: usize) -> bool {
    builtin.eq_ignore_ascii_case("ROUND") && args == 2
}

/// A typed rewrite's edit, and any that go with it.
pub struct TypedFix {
    /// What the fix rewrites: `at`, the whole call where `at` is only its
    /// name (a walk word, which the parser's finding names alone), or a
    /// call's name alone where only the name changes.
    pub at: At,
    pub text: String,
    /// The edits made with it: a retired sort's arguments, written as the
    /// typed sorts take them (`sort_arguments`).
    pub also: Vec<movement_parser::surface::Edit>,
    /// The fix keeps the meaning: from 5 `count` counts every item, as
    /// `LENGTH` of a list did and as `EXISTS` of one asked (any item at all).
    pub safe: bool,
}

pub struct TypedSpelling {
    pub found: Found,
    pub at: At,
    pub message: String,
    /// None where no rewrite keeps the call's meaning: the message says what
    /// to write by hand. A misuse always has one.
    pub fix: Option<TypedFix>,
    /// The call whose ordinary arity diagnostic this refusal says more
    /// precisely, and so replaces.
    pub replaces_arity_of: Option<At>,
}

/// How an operand is read: as the one value it is (a length, a membership),
/// or for its members (a fold).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Value,
    Members,
    /// A field read off each member of a list (`MExpr::Member`, the list its
    /// object): what an older sort key answers, as a list's members are
    /// (`ValueKind::List`). Untyped where the list or its members are; `None`
    /// where its members are no records, or have no such field.
    KeyOfEach,
    /// One value, for its own type (`members::one_value`): what the retired
    /// `Text.from` and a parameter that takes text read.
    One,
    /// One part of a text: an interpolated part (`"${x}"`) or an argument
    /// of `Text.concat` (`Respelled::TextPart`). `None` where the text rule
    /// refuses it already (`values::refused_in_text`); a list as `Joined`
    /// ; a union with a list arm as
    /// `MayBeList`; otherwise as `One`.
    Part,
    /// A list joined into text (`Respelled::TextMembers`): as `Members`, and
    /// `None` where the join rule refuses its members already
    /// (`values::refused_as_value`).
    JoinedMembers,
}

/// What an operand is, where the checker can tell.
/// `one_record`: the operand is a field read off the hop's record inside
/// walk brackets, written as the walk read to that hop (`read_off_hop`), and
/// is that one record's field.
pub type KindOf<'k> = dyn FnMut(&MExpr, Reading, bool) -> Option<ValueKind> + 'k;

/// Whether a callee, as written, names the built-in (a program's own
/// function called `round` is not `Number.round`).
pub type IsBuiltin<'b> = dyn Fn(&str) -> bool + 'b;

/// Whether a name is bound where the tree is written, so that a remedy's
/// closure may not take it as its parameter (`members::free_param`).
pub type IsBound<'b> = dyn Fn(&str) -> bool + 'b;

/// What the names a tree is written with are.
pub struct Names<'n> {
    pub builtin: &'n IsBuiltin<'n>,
    pub bound: &'n IsBound<'n>,
    /// The walk a block head is, and which of its hops' WHEREs the host
    /// judges on each arrival; `None` outside a head.
    pub head: Option<(*const MExpr, crate::families::calls::JudgedHops)>,
    /// The text a call the check moved out of the slot was written as, by
    /// the name that holds its place.
    pub hoisted: &'n dyn Fn(&str) -> Option<String>,
}

fn is_list(kind: Option<ValueKind>) -> bool {
    matches!(kind, Some(ValueKind::List(_)))
}

/// A walk read up to and including one hop (its WHERE, ORDER BY and LIMIT
/// left out): a field read off that hop's record is typed as this walk read
/// for the field (`ch-[m:Messages]->.Tags`).
type WalkTo = MExpr;

/// What is in scope inside walk brackets: each alias and the walk to its
/// hop, and the walk to the hop whose brackets these are (a hop's alias read
/// there is parsed as the bare field, `MExpr::Name::field`).
#[derive(Clone, Default)]
struct WalkScope {
    aliases: Vec<(String, WalkTo)>,
    hop: Option<WalkTo>,
    /// The alias of the hop whose brackets these are.
    own: Option<String>,
    /// The WHERE these brackets hold, as written.
    where_: Option<At>,
    /// How the host judges that WHERE on each arrival: every hop's of a
    /// listen's head (`All`), the last hop's of a wait's (`Last`).
    judged: Option<crate::families::calls::JudgedHops>,
}

impl WalkScope {
    fn alias(&self, name: &str) -> Option<&WalkTo> {
        self.aliases.iter().rev().find(|(alias, _)| alias == name).map(|(_, walk)| walk)
    }
}

/// Every typed respelling in `tree`, `kind_of` giving what an operand is
/// where the checker can tell.
pub fn typed_spellings(tree: &MExpr, raw: &str, kind_of: &mut KindOf<'_>, names: &Names<'_>) -> Vec<TypedSpelling> {
    let src = Utf16::new(raw);
    let mut out = Vec::new();
    visit(tree, None, (&src, names), kind_of, &mut out);
    out
}

/// The text the tree was parsed from, and what its names are.
type Reader<'r> = (&'r Utf16, &'r Names<'r>);

/// `walk` is `None` outside walk brackets.
fn visit(e: &MExpr, walk: Option<&WalkScope>, read: Reader<'_>, kind_of: &mut KindOf<'_>, out: &mut Vec<TypedSpelling>) {
    match e {
        MExpr::Path { root, hops, at } => {
            if let Some(root) = root {
                visit(root, walk, read, kind_of, out);
            }
            let mut scope = walk.cloned().unwrap_or_default();
            // A walk off an alias continues that alias's walk.
            let (base_root, mut prefix) = match (root.as_deref(), &scope) {
                (Some(MExpr::Name { name, field: false, .. }), scope) => match scope.alias(&name.text) {
                    Some(MExpr::Path { root, hops, .. }) => (root.clone(), hops.clone()),
                    _ => (root.clone(), Vec::new()),
                },
                _ => (root.clone(), Vec::new()),
            };
            let head = read.1.head.filter(|(walk, _)| std::ptr::eq(*walk, e)).map(|(_, judged)| judged);
            for (index, hop) in hops.iter().enumerate() {
                use crate::families::calls::JudgedHops;
                scope.judged = match head {
                    Some(JudgedHops::All) => Some(JudgedHops::All),
                    Some(JudgedHops::Last) if index + 1 == hops.len() => Some(JudgedHops::Last),
                    _ => None,
                };
                prefix.push(movement_parser::tree::Hop { where_: None, order_by: None, limit: None, ..hop.clone() });
                let to_here = MExpr::Path { root: base_root.clone(), hops: prefix.clone(), at: *at };
                if let Some(alias) = &hop.alias {
                    scope.aliases.push((alias.text.clone(), to_here.clone()));
                }
                scope.hop = Some(to_here);
                scope.own = hop.alias.as_ref().map(|a| a.text.clone());
                if let Some(w) = &hop.where_ {
                    scope.where_ = Some(w.at());
                    visit(w, Some(&scope), read, kind_of, out);
                }
                if let Some(config) = &hop.config {
                    for member in &config.entries {
                        match member {
                            movement_parser::tree::MapMember::Entry { value, .. } => visit(value, walk, read, kind_of, out),
                            movement_parser::tree::MapMember::Spread(s) => visit(&s.expr, walk, read, kind_of, out),
                        }
                    }
                }
                if let Some(order) = &hop.order_by {
                    visit(&order.key, Some(&scope), read, kind_of, out);
                }
            }
            return;
        }
        MExpr::Where { source, predicate, .. } => {
            visit(source, walk, read, kind_of, out);
            let scope = WalkScope { where_: Some(predicate.at()), ..walk.cloned().unwrap_or_default() };
            visit(predicate, Some(&scope), read, kind_of, out);
            return;
        }
        _ => {}
    }
    for child in expression_children(e) {
        visit(child, walk, read, kind_of, out);
    }
    if let MExpr::String { parts, .. } = e {
        out.extend(parts.iter().filter_map(|part| match part {
            movement_parser::tree::StringPart::Expr(part) => interpolated_list(part, walk, read, kind_of),
            movement_parser::tree::StringPart::Text(_) => None,
        }));
        return;
    }
    let written = as_text_calls(e, walk, read, kind_of);
    if !written.is_empty() {
        out.extend(written);
        return;
    }
    match walk {
        None => out.extend(here(e, read, kind_of)),
        Some(scope) => out.extend(in_walk(e, scope, read, kind_of)),
    }
}

/// Inside walk brackets, a length is spelled as outside them: a list's is
/// `count(xs)`, text's `Text.length(t)`. The parser respells the walk word
/// `LENGTH` to `Text.length`, whose tree is the walk word's; on a list that
/// is a misuse, so the checker, which can see the field's type, names
/// `count`. `count` lowers to a fold, not to the walk word's function, so its
/// fix is the author's to take, not one `listen-fire upgrade` applies unasked.
///
/// A retired fold is judged as it is outside them, the field read off the
/// hop's record typed as that record's own (`List.sum(o.Scores)`).
fn in_walk(e: &MExpr, scope: &WalkScope, (src, names): Reader<'_>, kind_of: &mut KindOf<'_>) -> Option<TypedSpelling> {
    if let MExpr::Binary { op: BinaryOp::In | BinaryOp::Contains, left, right, at, spelled: Spelled::Operator } = e
        && [left, right].into_iter().any(|operand| is_bare_field(operand, scope, names))
    {
        return Some(TypedSpelling { found: Found::Covered, at: *at, message: String::new(), fix: None, replaces_arity_of: None });
    }
    if let MExpr::Binary { .. } = e {
        let mut kind_of_operand = |mut operand: &MExpr| {
            while let MExpr::Paren { expr, .. } = operand {
                operand = expr;
            }
            let typed = read_off_hop(operand, scope);
            kind_of(typed.as_ref().unwrap_or(operand), Reading::Value, typed.is_some())
        };
        return membership(e, (Place::InBrackets, scope.own.as_deref()), (src, names), &mut kind_of_operand);
    }
    let builtin = names.builtin;
    let MExpr::Call { callee, args, at } = e else { return None };
    let MExpr::Name { name, .. } = callee.as_ref() else { return None };
    let text = |at: At| src.text(at.start, at.end);
    let written = text(callee.at());
    if let [number, places] = args.as_slice()
        && is_round_with_places(&name.text, args.len())
        && builtin(&name.text)
    {
        let typed = read_off_hop(&places.value, scope);
        let places_kind = kind_of(typed.as_ref().unwrap_or(&places.value), Reading::Value, typed.is_some());
        // The walk word `ROUND` is the parser's finding at its name alone.
        let found = if written == "Number.round" { (Found::OldShape, *at) } else { (Found::Respell, callee.at()) };
        return Some(round_with_places(found, (*at, callee.at()), (&text(number.value.at()), &text(places.value.at())), places_kind));
    }
    if let Some((retirement, arg, sort)) = retired_list(&name.text, args, src) {
        let typed = read_off_hop(arg, scope);
        let list = typed.as_ref().unwrap_or(arg);
        let call = Call { src, at: *at, callee: callee.at(), written: &written, list: None };
        if let Some(key) = sort.as_ref().and_then(|s| s.key.as_ref()) {
            let answers = kind_of(&each_field(list, key.field), Reading::KeyOfEach, typed.is_some());
            return retired_by_field(retirement, answers, &call, sort.as_ref()?);
        }
        let Some(ValueKind::List(members)) = kind_of(list, Reading::Members, typed.is_some()) else { return None };
        return retired_fold(retirement, &members, &call, sort.as_ref());
    }
    let [arg] = args.as_slice() else { return None };
    if !name.text.eq_ignore_ascii_case("LENGTH") {
        return None;
    }
    let arg = &arg.value;
    let typed = read_off_hop(arg, scope);
    if !is_list(kind_of(typed.as_ref().unwrap_or(arg), Reading::Value, typed.is_some())) {
        return None;
    }
    Some(list_length(&Length { at: *at, callee: callee.at(), written: &written, list: list_as_written(arg, src) }, Place::InBrackets))
}

/// `Text.length(xs)` of a list, or an older spelling of a length (`LENGTH`)
/// of one: its call, its callee as written, and the list as written (`None`
/// where it cannot be quoted: a call the check hoisted out of the slot).
struct Length<'l> {
    at: At,
    callee: At,
    written: &'l str,
    list: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Outside,
    InBrackets,
}

/// What `count` answers otherwise than the old length of a list: a list
/// field a module hands back as the empty text (as a sheet does for an empty
/// cell) was no characters long, and is one member to a count
/// (`embed::parsed_answers`). Over a list, an empty one and an absent one
/// they answer alike.
const EMPTY_LIST_COUNTED: &str = "the old call answered 0 for a list field that holds an empty text, where `count` answers 1";

/// The refusal of a list's length written as text's, and its remedy: the
/// callee becomes `count`, the argument left as it is written (so the call
/// printed is the author's own). The fix is made only when asked: see
/// `EMPTY_LIST_COUNTED`. A walk pushes neither to a host (each is evaluated
/// by the run), and a listen's judge and a wait fold `count` as a run does.
/// An older spelling inside walk brackets is the parser's finding at its
/// name alone (a walk word), outside at the whole call.
fn list_length(length: &Length<'_>, place: Place) -> TypedSpelling {
    let Length { at, callee, written, list } = length;
    let (at, callee) = (*at, *callee);
    let fix = Some(TypedFix { at: callee, text: "count".into(), also: Vec::new(), safe: false });
    let asked = format!("; {EMPTY_LIST_COUNTED}, so `listen-fire upgrade --all` applies it");
    let written_as = match list {
        Some(list) => format!("is written `count({list})`"),
        None => "is counted with `count`".to_string(),
    };
    match (*written == "Text.length", place) {
        (true, _) => TypedSpelling {
            found: Found::Misuse,
            at,
            message: match list {
                Some(list) => format!("`Text.length` takes text; a list's length is `count({list})`{asked}"),
                None => format!("`Text.length` takes text; a list is counted with `count`{asked}"),
            },
            fix,
            replaces_arity_of: None,
        },
        (false, Place::Outside) => TypedSpelling { found: Found::Respell, at, message: format!("the retired spelling `{written}` of a list {written_as}{asked}"), fix, replaces_arity_of: None },
        (false, Place::InBrackets) => TypedSpelling {
            found: Found::Respell,
            at: callee,
            message: format!("inside walk brackets `{written}` of a list {written_as}, as it is outside them{asked}"),
            fix,
            replaces_arity_of: None,
        },
    }
}

/// A field read off the hop's record (`o.Amount`, or the bare field the
/// parser reads it into), as the walk read for that field, which the checker
/// types; `None` for anything else, typed as written.
fn read_off_hop(arg: &MExpr, scope: &WalkScope) -> Option<MExpr> {
    let read_off = |walk: &WalkTo, property: &movement_parser::tree::Name, at: At| MExpr::Member { object: Box::new(walk.clone()), property: property.clone(), optional: false, at };
    match arg {
        MExpr::Name { name, field: true, at } => scope.hop.as_ref().map(|walk| read_off(walk, name, *at)),
        MExpr::Member { object, property, optional: false, at } => match object.as_ref() {
            MExpr::Name { name, field: false, .. } => scope.alias(&name.text).map(|walk| read_off(walk, property, *at)),
            _ => None,
        },
        _ => None,
    }
}

/// The refusal of `Number.round(x, places)` (`is_round_with_places`). Only
/// places that are a number that is never absent can be handed to
/// `Number.toPrecision`: there the remedy is that call, a rename of the
/// callee (so a nested refusal's rewrite never overlaps it), and unsafe, as
/// the old call ignored its places. Otherwise no call is printed, since that
/// call would itself be refused. `call` is the call and its callee.
fn round_with_places((found, at): (Found, At), (call, callee): (At, At), (number, places): (&str, &str), places_kind: Option<ValueKind>) -> TypedSpelling {
    let refused = "Number.round takes one number and answers a whole number, and the places it was given were never used";
    let (message, fix) = match places_kind {
        Some(ValueKind::Number) => (
            format!("{refused}: to keep {places} decimal places write `Number.toPrecision({number}, {places})`"),
            Some(TypedFix { at: callee, text: "Number.toPrecision".into(), also: Vec::new(), safe: false }),
        ),
        _ => (format!("{refused}: Number.toPrecision keeps decimal places, and takes the number of places as a number that is never absent"), None),
    };
    TypedSpelling { found, at, message, fix, replaces_arity_of: Some(call) }
}

/// A retired built-in that takes one list (`List.sum(xs)`, `sort(xs)`), as
/// the tree holds it: what replaces it, the list, and for the retired sort
/// its arguments as the typed sorts take them (the parser's
/// `sort_arguments`, an order and the older field key among them).
fn retired_list<'e>(name: &str, args: &'e [movement_parser::tree::CallArg], src: &Utf16) -> Option<(&'static Retirement, &'e MExpr, Option<SortArguments<'e>>)> {
    let retirement = movement_parser::surface::table::retirement(name).filter(|r| r.canonical.eq_ignore_ascii_case(name) && r.reads == Reads::Members)?;
    if name.eq_ignore_ascii_case("SORT") {
        let sort = movement_parser::surface::canonical::sort_arguments(args, src)?;
        return Some((retirement, sort.list, Some(sort)));
    }
    match args {
        [list] => Some((retirement, &list.value, None)),
        _ => None,
    }
}

/// `field` read off each member of `list`: what an older sort key answers
/// (`Reading::KeyOfEach`).
fn each_field(list: &MExpr, field: &movement_parser::tree::Name) -> MExpr {
    MExpr::Member { object: Box::new(list.clone()), property: field.clone(), optional: false, at: field.at }
}

fn here(e: &MExpr, (src, names): Reader<'_>, kind_of: &mut KindOf<'_>) -> Option<TypedSpelling> {
    let builtin = names.builtin;
    let text = |at: At| src.text(at.start, at.end);
    if let MExpr::Call { callee, args, at } = e
        && let MExpr::Name { name, .. } = callee.as_ref()
        && let Some((retirement, arg, sort)) = retired_list(&name.text, args, src)
    {
        let written = text(callee.at());
        let list = match arg {
            MExpr::Name { name, .. } if crate::families::calls::is_nested_call_name(&name.text) => (names.hoisted)(&name.text),
            _ => list_as_written(arg, src),
        };
        let call = Call { src, at: *at, callee: callee.at(), written: &written, list };
        if let Some(key) = sort.as_ref().and_then(|s| s.key.as_ref()) {
            let answers = kind_of(&each_field(arg, key.field), Reading::KeyOfEach, false);
            return retired_by_field(retirement, answers, &call, sort.as_ref()?);
        }
        let Some(ValueKind::List(members)) = kind_of(arg, Reading::Members, false) else { return None };
        return retired_fold(retirement, &members, &call, sort.as_ref());
    }
    match e {
        MExpr::Call { callee, args, at } if args.len() == 2 => {
            let MExpr::Name { name, .. } = callee.as_ref() else { return None };
            if !is_round_with_places(&name.text, args.len()) || !builtin(&name.text) {
                return None;
            }
            let found = if text(callee.at()) == "Number.round" { Found::OldShape } else { Found::Respell };
            let places_kind = kind_of(&args[1].value, Reading::Value, false);
            Some(round_with_places((found, *at), (*at, callee.at()), (&text(args[0].value.at()), &text(args[1].value.at())), places_kind))
        }
        MExpr::Call { callee, args, at } if args.len() == 1 => {
            let MExpr::Name { name, .. } = callee.as_ref() else { return None };
            let canonical = name.text.to_ascii_uppercase();
            let arg = &args[0].value;
            let written = text(callee.at());
            if canonical == "LENGTH" && is_list(kind_of(arg, Reading::Value, false)) {
                return Some(list_length(&Length { at: *at, callee: callee.at(), written: &written, list: list_as_written(arg, src) }, Place::Outside));
            }
            if canonical == "EXISTS" && !matches!(arg, MExpr::Path { .. } | MExpr::Where { .. }) && is_list(kind_of(arg, Reading::Value, false)) {
                let (open, close) = if whole(src, *at) { ("", "") } else { ("(", ")") };
                // Where the list cannot be quoted (a call the check hoisted
                // out of the slot), the callee is renamed and the comparison
                // added after the call, the argument left as written.
                let (message, fix) = match list_as_written(arg, src) {
                    Some(list) => {
                        let count = format!("count({list}) > 0");
                        (format!("the retired spelling `{written}` of a list is written `{count}`"), TypedFix { at: *at, text: format!("{open}{count}{close}"), also: Vec::new(), safe: true })
                    }
                    None => (
                        format!("the retired spelling `{written}` of a list is written as its count above 0, with `count`"),
                        TypedFix {
                            at: callee.at(),
                            text: format!("{open}count"),
                            also: vec![movement_parser::surface::Edit { at: At { start: at.end, end: at.end }, text: format!(" > 0{close}") }],
                            safe: true,
                        },
                    ),
                };
                return Some(TypedSpelling { found: Found::Respell, at: *at, message, fix: Some(fix), replaces_arity_of: None });
            }
            None
        }
        MExpr::Binary { .. } => membership(e, (Place::Outside, None), (src, names), &mut |operand| kind_of(operand, Reading::Value, false)),
        _ => None,
    }
}

/// A name written bare inside walk brackets that the walk field finding
/// takes for a field (`walk_fields`' `is_field`): no alias, no `edge`, no
/// name the scope binds.
fn is_bare_field(mut operand: &MExpr, scope: &WalkScope, names: &Names<'_>) -> bool {
    while let MExpr::Paren { expr, .. } = operand {
        operand = expr;
    }
    let MExpr::Name { name, field: false, .. } = operand else { return false };
    scope.alias(&name.text).is_none() && !name.text.eq_ignore_ascii_case("edge") && !(names.bound)(&name.text)
}

/// A list holding a value, or text holding text, by what the operand IS:
/// `List.includes(xs, v)`, `Text.includes(t, v)`. Either call on the other
/// kind is a misuse. The retired operators (`t CONTAINS v`, and `v IN xs`
/// where the parser retires it) take the call their operand's kind decides;
/// where the checker cannot tell (a JSON value), the parser's finding names
/// both, with no fix, not even under `--all`. A fix copies the operands as written. Outside walk brackets a list's
/// `CONTAINS` and its call lower to different trees (`contains`, `in`), so
/// that fix waits for `--all`; inside them a value that reads nothing off
/// the hop's record lowers to the same tree either way
/// (movement_parser::lowering, `membership`), and so does `Text.includes`.
/// `IN` and `List.includes` are one node. `IN` over text never matched, so
/// its `Text.includes` waits for `--all`.
fn membership(e: &MExpr, (place, own): (Place, Option<&str>), (src, names): Reader<'_>, kind_of: &mut dyn FnMut(&MExpr) -> Option<ValueKind>) -> Option<TypedSpelling> {
    let MExpr::Binary { op, left, right, at, spelled } = e else { return None };
    let (held_by, value) = match op {
        BinaryOp::Contains => (left, right),
        BinaryOp::In => (right, left),
        _ => return None,
    };
    let operand = |e: &MExpr| match e {
        MExpr::Name { name, .. } if crate::families::calls::is_nested_call_name(&name.text) => (names.hoisted)(&name.text),
        _ => Some(src.text(e.at().start, e.at().end)),
    };
    let call = |callee: &str, safe: bool| Some(TypedFix { at: *at, text: format!("{callee}({}, {})", operand(held_by)?, operand(value)?), also: Vec::new(), safe });
    let kind = kind_of(held_by);
    let (is_list, is_text) = (is_list(kind.clone()), kind == Some(ValueKind::Text));
    let same_tree = place == Place::InBrackets && !movement_parser::lowering::keeps_in(value, held_by, own);
    let said = |message: &str, fix: Option<TypedFix>| Some(TypedSpelling { found: Found::Respell, at: *at, message: message.into(), fix, replaces_arity_of: None });
    let misuse = |message: &str, fix: Option<TypedFix>| Some(TypedSpelling { found: Found::Misuse, at: *at, message: message.into(), fix, replaces_arity_of: None });
    match (spelled, op) {
        (Spelled::Call, BinaryOp::Contains) if is_list => misuse("`Text.includes` takes text; a list holds a value by `List.includes(xs, v)`", call("List.includes", false)),
        (Spelled::Call, BinaryOp::In) if is_text => misuse("`List.includes` takes a list; text holds text by `Text.includes(t, v)`", call("Text.includes", false)),
        (Spelled::Call, _) => None,
        (Spelled::Operator, BinaryOp::Contains) if is_list => said("the retired spelling `CONTAINS` is written `List.includes(xs, v)` for a list", call("List.includes", same_tree)),
        (Spelled::Operator, BinaryOp::Contains) if is_text => said("the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text", call("Text.includes", true)),
        // `List.includes(xs, v)` reads into the node `v IN xs` is, whatever
        // either side reads.
        (Spelled::Operator, BinaryOp::In) if is_list => said("the retired spelling `IN` is written `List.includes(xs, v)` for a list", call("List.includes", true)),
        // The engine's `in` never found a value in text
        // (movement-engine filter.rs `compare_values`): the call changes what
        // the test answers.
        (Spelled::Operator, BinaryOp::In) if is_text => said(
            "the retired spelling `IN` is written `Text.includes(t, v)` for text; the old test never matched text, where `Text.includes` tests for a part of it, so `listen-fire upgrade --all` applies it",
            call("Text.includes", false),
        ),
        (Spelled::Operator, _) => None,
    }
}

// ── A value written as text ──
//
// The retired `Text.from(x)` is rewritten to `x`'s own type's text
// (`table::as_text`); a function that takes text (`File.from`, `fail`)
// given another value writes it as text first, with the same call. Each
// fix is made of edits around the argument, never of its text (a call the
// check hoisted out of the slot holds only its name there).

/// A call's parentheses as written: just after its `(`, and its `)`.
fn parentheses(src: &Utf16, callee: At, at: At) -> Option<(usize, usize)> {
    let units = src.units();
    let open = (callee.end..at.end).find(|&i| units[i] == u16::from(b'('))? + 1;
    let close = at.end.checked_sub(1).filter(|&i| i >= open && units[i] == u16::from(b')'))?;
    Some((open, close))
}

/// The edits that leave a call's one argument where the call was (its
/// callee and the whole call): its parentheses go too, where nothing around
/// it reads it otherwise and they hold no line break, which outside them
/// ends the slot; otherwise the callee alone.
pub(crate) fn unwrapped(src: &Utf16, (callee, at): (At, At), arg: &MExpr) -> Option<Vec<(At, String)>> {
    let (open, close) = parentheses(src, callee, at)?;
    Some(if (is_primary(arg) || whole(src, at)) && !over_lines(src, at) {
        vec![(At { start: callee.start, end: open }, String::new()), (At { start: close, end: at.end }, String::new())]
    } else {
        vec![(callee, String::new())]
    })
}

/// Whether the text at `at` holds a line break.
fn over_lines(src: &Utf16, at: At) -> bool {
    src.units()[at.start..at.end].iter().any(|&u| u == u16::from(b'\n') || u == u16::from(b'\r'))
}

/// `text` (the call at `at`) with `edits` made, each an extent inside it.
fn edited(src: &Utf16, at: At, edits: &[(At, &str)]) -> String {
    let mut edits = edits.to_vec();
    edits.sort_by_key(|(e, _)| std::cmp::Reverse(e.start));
    let mut units = src.units()[at.start..at.end].to_vec();
    for (e, text) in edits {
        units.splice(e.start - at.start..e.end - at.start, text.encode_utf16());
    }
    String::from_utf16_lossy(&units)
}

/// The argument as written, for a message to print a call over: `None`
/// where it cannot be quoted (`list_as_written`), or where it calls a
/// retired spelling itself, which a message never offers (that call has
/// its own refusal and fix).
fn quotable(arg: &MExpr, src: &Utf16) -> Option<String> {
    list_as_written(arg, src).filter(|_| !calls_retired(arg))
}

/// `quotable`, for a fix of another family that copies an operand.
pub(crate) fn quotable_operand(operand: &MExpr, src: &Utf16) -> Option<String> {
    quotable(operand, src)
}

/// A name or a field read: what `"${…}"` can be written around in a remedy
/// that prints the call. Never a call or an index (a text literal in the
/// part), whose remedy names the form and leaves the call out.
fn is_plain(e: &MExpr) -> bool {
    match e {
        MExpr::Name { .. } => true,
        MExpr::Member { object, .. } => is_plain(object),
        _ => false,
    }
}

/// `is_plain` of an expression as written, on one line.
pub fn is_plain_read(raw: &str) -> bool {
    !raw.contains(['\n', '"']) && movement_parser::expr::parse_expression(raw).is_ok_and(|tree| is_plain(&tree))
}

/// The argument as written where `"${…}"` can be written around it.
fn interpolable(arg: &MExpr, src: &Utf16) -> Option<String> {
    quotable(arg, src).filter(|text| is_plain(arg) && !text.contains(['\n', '"']))
}

/// Whether `e` calls a retired spelling anywhere in it.
pub fn calls_retired(e: &MExpr) -> bool {
    let retired = matches!(e, MExpr::Call { callee, .. } if matches!(callee.as_ref(), MExpr::Name { name, .. } if movement_parser::surface::table::by_canonical(&name.text).is_some_and(|row| row.retired)));
    retired || expression_children(e).into_iter().any(calls_retired)
}

/// Whether a WHERE written as `text` is handed to the module that lists
/// the records, as the walk rule decides (`walks::is_pure_predicate`).
fn pushed_down(text: &str) -> bool {
    movement_parser::expr::parse_expression(text)
        .ok()
        .and_then(|tree| movement_parser::lowering::lower_expression(&tree, text).ok())
        .is_some_and(|lowered| crate::families::walks::is_pure_predicate(&lowered))
}

/// Whether making `edits` changes whether the WHERE at `where_` (`None`
/// outside walk brackets) is handed to the module, either way: a fix that
/// does is asked, as the module may compare otherwise than the run.
fn changes_pushdown(src: &Utf16, where_: Option<At>, edits: &[(At, &str)]) -> bool {
    where_.is_some_and(|w| pushed_down(&src.text(w.start, w.end)) != pushed_down(&edited(src, w, edits)))
}

/// An expression a call can be dropped from around and still read as it
/// did: one that binds tighter than any operator.
fn is_primary(e: &MExpr) -> bool {
    matches!(e, MExpr::Literal { .. } | MExpr::String { .. } | MExpr::Name { .. } | MExpr::Special { .. } | MExpr::Paren { .. } | MExpr::List { .. } | MExpr::Map { .. } | MExpr::Member { .. } | MExpr::Index { .. } | MExpr::Call { .. } | MExpr::Path { .. })
}

/// The retired `Text.from(x)`, and each argument of a call whose parameter
/// takes text (`Param::respelled`) given another value: each judged by
/// what the value is, one diagnostic per argument. `walk` is the scope
/// inside walk brackets.
fn as_text_calls(e: &MExpr, walk: Option<&WalkScope>, read: Reader<'_>, kind_of: &mut KindOf<'_>) -> Vec<TypedSpelling> {
    let (found, untyped) = as_text_calls_printing(e, walk, read, kind_of, true);
    // A call printed whole carries the remedy of its own argument only, so
    // it would still be refused for another that is wrong in another way: a
    // call with more wrong arguments than it has of the untyped kind (whose
    // message reads every one of them) prints none.
    let wrong = found.iter().filter(|f| matches!(f.found, Found::Misuse | Found::ListPart)).count();
    if wrong > 1 && wrong > untyped {
        return as_text_calls_printing(e, walk, read, kind_of, false).0;
    }
    found
}

/// `as_text_calls`, printing the whole call in a message where `print_call`
/// and every argument can be quoted; and how many of the diagnostics are for
/// an argument the checker cannot type.
fn as_text_calls_printing(e: &MExpr, walk: Option<&WalkScope>, (src, names): Reader<'_>, kind_of: &mut KindOf<'_>, print_call: bool) -> (Vec<TypedSpelling>, usize) {
    use crate::types::stdlib::Respelled;
    let none = || (Vec::new(), 0);
    let MExpr::Call { callee, args, at } = e else { return none() };
    // A namespace's function is a member of it (`DATETIME.TO_DATE`), a
    // built-in where nothing binds the namespace's name.
    let (name, builtin) = match callee.as_ref() {
        MExpr::Name { name, .. } => (name.text.clone(), (names.builtin)(&name.text)),
        MExpr::Member { object, property, .. } => match object.as_ref() {
            MExpr::Name { name: namespace, .. } => (format!("{}.{}", namespace.text, property.text), !(names.bound)(&namespace.text)),
            _ => return none(),
        },
        _ => return none(),
    };
    let read = |arg: &MExpr, reading: Reading, kind_of: &mut KindOf<'_>| {
        let typed = walk.and_then(|scope| read_off_hop(arg, scope));
        kind_of(typed.as_ref().unwrap_or(arg), reading, typed.is_some())
    };
    let one_of = |arg: &MExpr, kind_of: &mut KindOf<'_>| match read(arg, Reading::One, kind_of) {
        Some(ValueKind::One(one)) => one,
        _ => OneValue::Untyped,
    };
    if let Some(retirement) = movement_parser::surface::table::retirement(&name).filter(|r| r.reads == Reads::Value && r.canonical.eq_ignore_ascii_case(&name))
        && let [arg] = args.as_slice()
    {
        let one = one_of(&arg.value, kind_of);
        return (retired_value(retirement, &one, &AsWritten { src, at: *at, callee: callee.at(), arg: &arg.value, in_brackets: walk.is_some(), where_: walk.and_then(|scope| scope.where_) }).into_iter().collect(), 0);
    }
    if movement_parser::surface::table::by_canonical(&name).is_some_and(|row| row.retired) || !builtin {
        return none();
    }
    let Some(function) = crate::types::stdlib::builtin_under(&name.to_ascii_uppercase()).or_else(|| crate::types::stdlib::builtin_under(&name)) else { return none() };
    let callee_said = movement_parser::surface::table::spell(function.name);
    // A remedy's closure takes a name nothing around it holds; inside walk
    // brackets no closure can be written.
    let param = walk.is_none().then(|| crate::families::members::free_param(&src.text(0, src.len()), names.bound)).flatten();
    // The whole call is printed only where every argument can be quoted.
    let quoted = print_call && args.iter().all(|a| quotable(&a.value, src).is_some());
    let mut found = Vec::new();
    // Each argument the checker cannot type handed to a parameter that
    // refuses one; a list's members are the join's to judge (`joined_as_text`).
    let untyped: Vec<usize> = (0..args.len())
        .filter(|&index| {
            function.param_at(index).is_some_and(|p| p.untyped == crate::types::stdlib::Untyped::Refused)
                && read(&args[index].value, Reading::One, kind_of) == Some(ValueKind::One(OneValue::Untyped))
        })
        .collect();
    for &index in &untyped {
        let call = TakesCall { src, at: *at, callee: callee.at(), args, index, quoted, callee_said: &callee_said, where_: None };
        found.push(untyped_value(function, &call, &untyped));
    }
    for (index, arg) in args.iter().enumerate() {
        let Some(p) = function.param_at(index) else { continue };
        if untyped.contains(&index) {
            continue;
        }
        let arg = &arg.value;
        let (one, taken) = match p.respelled {
            Respelled::No | Respelled::List | Respelled::Retired => continue,
            Respelled::Takes => {
                let one = one_of(arg, kind_of);
                if let Some(row) = takes_rewrite(function, index, &one) {
                    let call = TakesCall { src, at: *at, callee: callee.at(), args, index, quoted, callee_said: &callee_said, where_: walk.and_then(|scope| scope.where_) };
                    found.push(taken_value(function, row, &one, &call));
                }
                continue;
            }
            Respelled::Converted => {
                let one = one_of(arg, kind_of);
                if let Some(conversion) = converted(function, index, &one) {
                    let call = AsWritten { src, at: *at, callee: callee.at(), arg, in_brackets: walk.is_some(), where_: walk.and_then(|scope| scope.where_) };
                    found.push(converted_value(function, conversion, &one, &call));
                }
                continue;
            }
            Respelled::TextMembers => {
                if let Some(ValueKind::Joined { members, may_be_absent, each_interpolated, over_records, .. }) = read(arg, Reading::JoinedMembers, kind_of) {
                    let call = JoinCall { over_records, src, at: *at, callee: callee.at(), list: arg, start: argument_start(src, (callee.at(), *at), args, index), may_be_absent, in_brackets: walk.map(|scope| scope.judged), param, quoted, each_interpolated };
                    found.extend(joined_as_text(&callee_said, &members, &call));
                }
                continue;
            }
            Respelled::NotText { joined_by } => (one_of(arg, kind_of), Taken { callee: &callee_said, of: MemberType::Text, argument: None, joined_by, param, row: None, value: None }),
            Respelled::TextPart { joined_by } => match read(arg, Reading::Part, kind_of) {
                Some(ValueKind::One(one)) => (one, Taken { callee: &callee_said, of: MemberType::Text, argument: Some(index + 1), joined_by, param, row: None, value: None }),
                Some(kind) => {
                    let part = ListPart { src, at: *at, written: Written::Argument { callee: &callee_said, n: index + 1 }, list: arg, param, where_: walk.and_then(|scope| scope.where_) };
                    found.extend(list_part(&part, &kind));
                    continue;
                }
                None => continue,
            },
        };
        if !crate::families::members::is_written_as_text(&one) {
            continue;
        }
        let start = argument_start(src, (callee.at(), *at), args, index);
        let wrap = |before: &str, after: &str| {
            let start = start?;
            let end = arg.at().end;
            Some(((At { start, end: start }, before.to_string()), (At { start: end, end }, after.to_string())))
        };
        let whole = |before: &str, after: &str| {
            let (b, a) = wrap(before, after)?;
            quoted.then(|| edited(src, *at, &[(b.0, &b.1), (a.0, &a.1)]))
        };
        let (mut message, fix) = not_taken(&taken, &one, &whole);
        let fix = fix.and_then(|(before, after, mut safe)| {
            let (b, a) = wrap(&before, &after)?;
            // A part of a text is the one argument a module can be handed
            // inside walk brackets, where it builds the text: asked where
            // the fix stops the WHERE being handed to it.
            let stops_pushdown = changes_pushdown(src, walk.and_then(|scope| scope.where_), &[(b.0, b.1.as_str()), (a.0, a.1.as_str())]);
            if stops_pushdown && safe {
                message.push_str(BUILT_BY_THE_MODULE);
                safe = false;
            }
            Some(TypedFix { at: b.0, text: b.1, also: vec![movement_parser::surface::Edit { at: a.0, text: a.1 }], safe })
        });
        found.push(TypedSpelling { found: Found::Misuse, at: *at, message, fix, replaces_arity_of: None });
    }
    (found, untyped.len())
}

/// Where the argument at `index` of a call (its callee and the whole call)
/// starts as written: its own start where it can be quoted; otherwise (a
/// call the check hoisted out of the slot, whose place holds its name) the
/// first character after the parenthesis or the comma before it.
fn argument_start(src: &Utf16, (callee, at): (At, At), args: &[movement_parser::tree::CallArg], index: usize) -> Option<usize> {
    let arg = &args.get(index)?.value;
    if list_as_written(arg, src).is_some() {
        return Some(arg.at().start);
    }
    let units = src.units();
    let after = match index {
        0 => parentheses(src, callee, at)?.0,
        _ => (args[index - 1].value.at().end..arg.at().end).find(|&i| units[i] == u16::from(b','))? + 1,
    };
    (after..arg.at().end).find(|&i| !char::from_u32(u32::from(units[i])).is_some_and(char::is_whitespace))
}

/// A `Text.join(xs, s)` call as written: the call, its callee, its list,
/// whether it is inside walk brackets, the closure parameter a remedy may
/// take (`None` where none can be written), and whether the whole call can
/// be quoted.
struct JoinCall<'c> {
    /// The list is a field read off a walk that holds many records: each
    /// member is one record's field, so `map` over the walk's records writes
    /// them as text. A field that is itself a list is no such read.
    over_records: bool,
    src: &'c Utf16,
    at: At,
    callee: At,
    list: &'c MExpr,
    /// Where the list starts as written (`argument_start`).
    start: Option<usize>,
    /// The list itself may be absent: it is mapped as `xs ?? []`, since
    /// `map` of nothing fails the run where the join answered empty text.
    may_be_absent: bool,
    /// Inside walk brackets, and how the host judges their WHERE where it
    /// is a block head's (`WalkScope::judged`).
    in_brackets: Option<Option<crate::families::calls::JudgedHops>>,
    param: Option<&'static str>,
    quoted: bool,
    /// Interpolation writes each member as it is (`ValueKind::Joined`).
    each_interpolated: bool,
}

/// A list handed to a function that takes a list of text, by what its
/// members are: numbers, booleans, dates and date and times mapped through
/// their own type's text (`table::as_text`), the list as written left
/// inside `map(…)`; otherwise what is true of them, with no fix. Members
/// that may be absent stay skipped: each text of an absent value is absent.
fn joined_as_text(callee: &str, members: &Members, call: &JoinCall<'_>) -> Option<TypedSpelling> {
    if !crate::families::members::members_written_as_text(members) {
        return None;
    }
    let src = call.src;
    let lead = format!("{callee} takes a list of text, and");
    let refuse = |message: String, fix: Option<TypedFix>| Some(TypedSpelling { found: Found::Misuse, at: call.at, message, fix, replaces_arity_of: None });
    let MemberKind::Of(of) = members.kind else {
        let xs = call.param.and_then(|_| quotable(call.list, src)).filter(|_| call.quoted);
        let separator = parentheses(src, call.callee, call.at).map(|(_, close)| src.text(call.list.at().end, close)).and_then(|rest| rest.trim_start().strip_prefix(',').map(|s| s.trim().to_string()));
        let conversion = Conversion { then: separator, param: call.param.unwrap_or("x"), ..Conversion::to(MemberType::Text, Some(callee.to_string())) };
        let explained = crate::families::members::explained(members, std::slice::from_ref(&conversion), xs.as_deref(), movement_parser::surface::table::OverText::Converted);
        // Interpolation writes each of several plain types as it is; a
        // member that is, or may be, a list it refuses.
        let each = match members.kind {
            MemberKind::Untyped => Some(explained.clone()),
            _ if call.each_interpolated => crate::families::members::each_written_out(members, &conversion, xs.as_deref()),
            _ => None,
        };
        return match each {
            Some(each) => refuse(format!("{lead} {each}"), None),
            None => refuse(format!("{lead} {explained}: write each as text first"), None),
        };
    };
    let what = crate::families::members::explained(members, &[], None, movement_parser::surface::table::OverText::Converted);
    let successor = movement_parser::surface::table::as_text(of);
    let change = |message: String| match successor.keeps.change() {
        Some(change) => (format!("{message}; {change}"), false),
        None => (message, true),
    };
    // No closure is written inside walk brackets. Where the host judges
    // the WHERE, testing the list after it changes what the head decides.
    if let Some(judged) = call.in_brackets {
        use crate::families::calls::JudgedHops;
        let instead = match judged {
            Some(JudgedHops::All) => "; in a listen's head the test decides which arrivals start a run, and tested in the block instead every arrival starts one",
            Some(JudgedHops::Last) => "; in a wait's head the test decides which arrival the wait takes, and tested after the wait it takes the first, whatever its list holds",
            Some(JudgedHops::None) | None => ", so test the list after the walk instead",
        };
        return refuse(format!("{lead} {what}: inside walk brackets no function can write them as text{instead}"), None);
    }
    // A field read off a walk's hop is written as text over the walk's
    // records, which every engine maps (`map` of the read itself runs only
    // once a walk over none hands back an empty list).
    if call.over_records
        && let MExpr::Member { object, optional: false, .. } = call.list
        && let MExpr::Path { hops, .. } = object.as_ref()
    {
        let over_records = hops.last().and_then(|hop| hop.alias.as_ref()).filter(|_| call.quoted && !calls_retired(object)).map(|alias| {
            let read = format!("{}{}", alias.text, src.text(object.at().end, call.list.at().end));
            let each = format!(", ({}) => {})", alias.text, successor.now.over(&read));
            edited(src, call.at, &[(At { start: call.list.at().start, end: call.list.at().start }, "map("), (At { start: object.at().end, end: call.list.at().end }, &each)])
        });
        let message = match over_records {
            Some(printed) => format!("{lead} {what}: write them as text first, over the walk's records — `{printed}`"),
            None => format!("{lead} {what}: write them as text first, over the walk's records with {}", successor.now.named()),
        };
        return refuse(change(message).0, None);
    }
    let Some(x) = call.param else {
        return refuse(change(format!("{lead} {what}: write them as text first, with `map` and {}", successor.now.named())).0, None);
    };
    let start = call.start?;
    let end = call.list.at().end;
    let (open, close) = mapped_as_empty(call.may_be_absent, call.list);
    let before = format!("map({open}");
    let after = format!("{close}, ({x}) => {})", successor.now.over(x));
    let printed = (call.quoted && quotable(call.list, src).is_some()).then(|| edited(src, call.at, &[(At { start, end: start }, &before), (At { start: end, end }, &after)]));
    let (message, safe) = change(match printed {
        Some(printed) => format!("{lead} {what}: write them as text first — `{printed}`"),
        None => format!("{lead} {what}: write them as text first, with {}", successor.now.named()),
    });
    refuse(message, Some(TypedFix { at: At { start, end: start }, text: before, also: vec![movement_parser::surface::Edit { at: At { start: end, end }, text: after }], safe }))
}

/// A part of an interpolated text (`"Tags: ${tags}"`) that is, or may be,
/// a list: refused at the part (`list_part`). Every other part is written
/// as it is: one value, or one the checker cannot type.
fn interpolated_list(part: &MExpr, walk: Option<&WalkScope>, (src, names): Reader<'_>, kind_of: &mut KindOf<'_>) -> Option<TypedSpelling> {
    let typed = walk.and_then(|scope| read_off_hop(part, scope));
    let kind = kind_of(typed.as_ref().unwrap_or(part), Reading::Part, typed.is_some())?;
    if matches!(kind, ValueKind::One(_)) {
        return None;
    }
    let param = walk.is_none().then(|| crate::families::members::free_param(&src.text(0, src.len()), names.bound)).flatten();
    list_part(&ListPart { src, at: part.at(), written: Written::Interpolated, list: part, param, where_: walk.and_then(|scope| scope.where_) }, &kind)
}

/// Where a list is written into text: a part of an interpolated text, or
/// an argument of `Text.concat` (its callee as spelled, and which). The two
/// lower to one tree, and draw one refusal.
#[derive(Clone, Copy)]
enum Written<'w> {
    Interpolated,
    Argument { callee: &'w str, n: usize },
}

impl Written<'_> {
    /// What the message says first: where the value is written, and that
    /// it `is` a list, or may be one.
    fn lead(self, is: &str) -> String {
        match self {
            Written::Interpolated => format!("A list is not written into text, and this part is {is}"),
            Written::Argument { callee, n } => format!("{callee} takes text in every argument, and argument {n} is {is}"),
        }
    }
}

/// A list written into text, as written: the text it was read from, where
/// the refusal is said, where it is written, the list (the part's or the
/// argument's expression), the closure parameter a remedy that maps it may
/// take (`None` where none can be written), and the WHERE it is in, inside
/// walk brackets.
struct ListPart<'p> {
    src: &'p Utf16,
    at: At,
    written: Written<'p>,
    list: &'p MExpr,
    param: Option<&'static str>,
    where_: Option<At>,
}

/// The one refusal of a list written into text (MOV_TEXT_PART_LIST), by what
/// `kind` says of it (`Reading::Part`), and its remedy: the list joined by a
/// comma, as the text wrote it (`stdlib::LIST_IN_TEXT_JOINED_BY`), its
/// members first written as text by their own type's function where they
/// are not text. The fix is two insertions around the list, never a
/// rewrite of it, and only where the join writes what the text wrote for
/// every value the type allows (movement-engine embed::text_part_list):
/// members that are text and never absent, in a list that comes in order.
/// A list that may itself be absent is joined as it is: absent, the text
/// wrote nothing and the join writes empty text.
fn list_part(part: &ListPart<'_>, kind: &ValueKind) -> Option<TypedSpelling> {
    let src = part.src;
    let separator = crate::types::stdlib::LIST_IN_TEXT_JOINED_BY;
    let join = movement_parser::surface::table::spell("JOIN");
    let refuse = |message: String, fix: Option<TypedFix>| Some(TypedSpelling { found: Found::ListPart, at: part.at, message, fix, replaces_arity_of: None });
    let (members, may_be_absent) = match kind {
        ValueKind::MayBeList(spelled) => return refuse(format!("{}: write each kind of value it may be as text first, a list with `{join}`", part.written.lead(&format!("{spelled}, which may be a list"))), None),
        ValueKind::Joined { in_no_order: true, .. } => {
            // A list in no particular order written as a field read off
            // something (a walk, a name holding a walk's records), or a name
            // holding one, may be read off the one record it holds.
            // The fix is that read, two insertions around the walk; never
            // unasked, as it fails the run where the walk lands on more.
            let one = match part.list {
                MExpr::Member { object, optional: false, .. } if matches!(object.as_ref(), MExpr::Path { .. } | MExpr::Name { .. }) => read_off_its_one_record(object, ")?", &src.text(object.at().end, part.list.at().end), src),
                // Written with `?.` already: only the `only(` and the `)` are added.
                MExpr::Member { object, optional: true, .. } if matches!(object.as_ref(), MExpr::Path { .. } | MExpr::Name { .. }) => read_off_its_one_record(object, ")", &src.text(object.at().end, part.list.at().end), src),
                MExpr::Name { .. } => read_off_its_one_record(part.list, ")", "", src),
                _ => None,
            };
            let (one, fix) = match one {
                Some((read, fix)) => (format!("where it holds one record, read the field off that one — `{read}`, which fails the run where there are more, so `listen-fire upgrade --all` applies it; otherwise "), Some(fix)),
                None => (String::new(), None),
            };
            return refuse(format!("{}: it comes back in no particular order: {one}order it first (`ORDER BY` on the hop it is read from), then join it with `{join}`", part.written.lead("a list")), fix);
        }
        ValueKind::Joined { members, may_be_absent, each_interpolated, .. } => match members.kind {
            MemberKind::Of(_) | MemberKind::Nothing => (members, *may_be_absent),
            MemberKind::Untyped => return refuse(each_written_out(part, members), None),
            MemberKind::Other(_) if *each_interpolated => return refuse(each_written_out(part, members), None),
            MemberKind::Other(_) | MemberKind::Unknown => {
                let what = crate::families::members::explained(members, &[], None, movement_parser::surface::table::OverText::Converted);
                return refuse(format!("{}; {what}: write each as text first, then join them with `{join}`", part.written.lead("a list")), None);
            }
        },
        _ => return None,
    };
    let lead = part.written.lead("a list");
    let start = list_as_written(part.list, src).map(|_| part.list.at().start);
    let end = part.list.at().end;
    let quoted = quotable(part.list, src);
    let (before, after) = match members.kind {
        MemberKind::Of(of @ (MemberType::Number | MemberType::Boolean | MemberType::Date | MemberType::Datetime)) => {
            let successor = movement_parser::surface::table::as_text(of);
            match part.param {
                Some(x) => {
                    let (open, close) = mapped_as_empty(may_be_absent, part.list);
                    (format!("{join}(map({open}"), format!("{close}, ({x}) => {}), {separator})", successor.now.over(x)))
                }
                None => return refuse(format!("{lead}: join it first, with `{join}`, each member written as text with {}", successor.now.named()), None),
            }
        }
        _ => (format!("{join}("), format!(", {separator})")),
    };
    let printed = quoted.as_ref().map(|xs| format!("{before}{xs}{after}"));
    let mut message = match &printed {
        Some(call) => format!("{lead}: join it first — `{call}`"),
        None => format!("{lead}: join it first, with `{join}`"),
    };
    let text = members.kind == MemberKind::Of(MemberType::Text);
    if text && members.may_be_absent {
        message.push_str(&format!("; the text wrote an absent member as empty text, where `{join}` skips it"));
    }
    let fix = start.filter(|_| text && !members.may_be_absent).map(|start| {
        let edits = [(At { start, end: start }, before.as_str()), (At { start: end, end }, after.as_str())];
        let safe = !changes_pushdown(src, part.where_, &edits);
        if !safe {
            message.push_str(BUILT_BY_THE_MODULE);
        }
        TypedFix { at: edits[0].0, text: before.clone(), also: vec![movement_parser::surface::Edit { at: edits[1].0, text: after.clone() }], safe }
    });
    refuse(message, fix)
}

/// `walk` read off the one record it holds: `only(` before it and `close`
/// after it, then `field` as written after it (`only(m-[:Lair]->)?.Title`).
/// The read as printed, and its fix: two insertions, never unasked, as it
/// fails the run where the walk lands on more. A text part's
/// (`list_part`) and a list where one value is taken's
/// (families::list_for_one).
pub(crate) fn read_off_its_one_record(walk: &MExpr, close: &str, field: &str, src: &Utf16) -> Option<(String, TypedFix)> {
    let only = movement_parser::surface::table::spell("ONLY");
    quotable(walk, src).map(|written| {
        let at = walk.at();
        let fix = TypedFix { at: At { start: at.start, end: at.start }, text: format!("{only}("), also: vec![movement_parser::surface::Edit { at: At { start: at.end, end: at.end }, text: close.to_string() }], safe: false };
        (format!("{only}({written}{close}{field}"), fix)
    })
}

/// What a fix inside walk brackets says where it stops the WHERE being
/// handed to the module, which built the old text itself.
const BUILT_BY_THE_MODULE: &str = "; inside walk brackets the old text could be built by the module itself, which may write it otherwise, so `listen-fire upgrade --all` applies it";

/// A list written into text whose members are each written out as they
/// are (`"${x}"`): members the checker cannot type, or of several plain
/// types. The remedy is the shared one (`members::each_written_out`).
fn each_written_out(part: &ListPart<'_>, members: &Members) -> String {
    let lead = part.written.lead("a list");
    let join = movement_parser::surface::table::spell("JOIN");
    let conversion = Conversion { then: Some(crate::types::stdlib::LIST_IN_TEXT_JOINED_BY.to_string()), param: part.param.unwrap_or("x"), ..Conversion::to(MemberType::Text, Some(join.clone())) };
    let xs = part.param.and_then(|_| quotable(part.list, part.src));
    match crate::families::members::each_written_out(members, &conversion, xs.as_deref()) {
        Some(said) => format!("{lead}; {said}"),
        None => format!("{lead}: write each member as text first, then join them with `{join}`"),
    }
}

/// How a list that may be absent is mapped: as `xs ?? []`, parenthesised
/// where it binds less tightly than `??`, since `map` of nothing fails the
/// run where a join of it answered empty text.
fn mapped_as_empty(may_be_absent: bool, list: &MExpr) -> (&'static str, &'static str) {
    match (may_be_absent, is_primary(list)) {
        (false, _) => ("", ""),
        (true, true) => ("", " ?? []"),
        (true, false) => ("(", ") ?? []"),
    }
}

/// A value the checker cannot type handed to a parameter that refuses one
/// (`Param::untyped`): one diagnostic at the argument, no fix (what it
/// holds is known only at run time), the message `not_taken`'s. The call it
/// prints reads every such argument of the call (`untyped`) first, so it
/// checks clean.
fn untyped_value(function: &crate::types::stdlib::Builtin, call: &TakesCall<'_>, untyped: &[usize]) -> TypedSpelling {
    let (src, at) = (call.src, call.at);
    let of = |index: usize| function.param_at(index).and_then(|p| p.ty.one()).expect("a parameter that refuses an untyped value takes one type");
    let param = function.param_at(call.index).expect("a parameter that refuses an untyped value");
    let refusing = function.params.iter().filter(|p| p.untyped == crate::types::stdlib::Untyped::Refused).count();
    let several = param.arity == crate::types::stdlib::Arity::Rest || refusing > 1;
    let value = interpolable(&call.args[call.index].value, src);
    let taken = Taken { callee: call.callee_said, of: of(call.index), argument: several.then_some(call.index + 1), joined_by: "", param: None, row: None, value: value.as_deref() };
    let around = |index: usize, before: &str, after: &str| -> Option<[(At, String); 2]> {
        let start = argument_start(src, (call.callee, at), call.args, index)?;
        let end = call.args[index].value.at().end;
        Some([(At { start, end: start }, before.to_string()), (At { start: end, end }, after.to_string())])
    };
    // A text literal is never written inside the part of another: where an
    // argument that is written as text is not a name or a field read, the
    // call is left out.
    let nested_text = |index: usize| crate::families::members::parse_of(of(index)).is_none() && interpolable(&call.args[index].value, src).is_none();
    let whole = |before: &str, after: &str| {
        if !call.quoted || untyped.iter().any(|&index| nested_text(index)) {
            return None;
        }
        let mut edits = Vec::new();
        for &index in untyped {
            let (before, after) = if index == call.index { (before.to_string(), after.to_string()) } else { untyped_read(of(index))? };
            edits.extend(around(index, &before, &after)?);
        }
        Some(edited(src, at, &edits.iter().map(|(at, text)| (*at, text.as_str())).collect::<Vec<_>>()))
    };
    let (message, _) = not_taken(&taken, &OneValue::Untyped, &whole);
    TypedSpelling { found: Found::Misuse, at, message, fix: None, replaces_arity_of: None }
}

/// What reads a value the checker cannot type as `of`, written around it:
/// its parse function, or for text interpolation, which writes any plain
/// value. `None` for a boolean, which no function reads a value as.
fn untyped_read(of: MemberType) -> Option<(String, String)> {
    match (crate::families::members::parse_of(of), of) {
        (Some(parse), _) => Some((format!("{parse}("), ")".to_string())),
        (None, MemberType::Boolean) => None,
        (None, _) => Some(("\"${".to_string(), "}\"".to_string())),
    }
}

/// What a function that reads its one value as one type
/// (`Builtin::converts_to`) says of a value of another type: its successor
/// in the row of what it reads (`table::as_type`), or what the call did
/// with it (`Retirement::unread`, said of the row's own call alone).
#[derive(Clone, Copy)]
pub enum Converted {
    Now(&'static Successor),
    Unread(&'static str),
}

/// `one` handed to `function`'s argument at `index`, where the function
/// reads it as another type and the row of that type says what it is:
/// the one test the argument check and the typed rewrite read
/// (`Respelled::Converted`), so the call draws one diagnostic. `None`
/// where it takes the value, or nothing more is said than the ordinary
/// mismatch.
pub fn converted(function: &crate::types::stdlib::Builtin, index: usize, one: &OneValue) -> Option<(MemberType, Converted)> {
    let to = function.converts_to?;
    let param = function.param_at(index)?;
    let OneValue::Of { of, .. } = *one else { return None };
    if param.ty.one() == Some(of) {
        return None;
    }
    let row = movement_parser::surface::table::as_type(to)?;
    let said = match row.successor(of) {
        Some(successor) => Converted::Now(successor),
        None => Converted::Unread(row.unread(of).filter(|_| row.canonical.eq_ignore_ascii_case(function.name))?),
    };
    Some((to, said))
}

/// `one` handed to a parameter that takes one date or one date and time
/// (`Respelled::Takes`): the function's row of what it writes for a value
/// of that type, the one test the argument check and the typed rewrite
/// read, so the call draws one diagnostic. `None` where it takes the value,
/// or nothing more is said than the ordinary mismatch (a number, a list).
pub fn takes_rewrite(function: &crate::types::stdlib::Builtin, index: usize, one: &OneValue) -> Option<&'static movement_parser::surface::table::Takes> {
    let param = function.param_at(index)?;
    let OneValue::Of { of, .. } = *one else { return None };
    if param.ty.one() == Some(of) {
        return None;
    }
    movement_parser::surface::table::takes_row(function.name, of)
}

/// A call whose argument at `index` is handed to a parameter that takes a
/// date or a date and time, as written.
struct TakesCall<'c> {
    src: &'c Utf16,
    at: At,
    callee: At,
    args: &'c [movement_parser::tree::CallArg],
    index: usize,
    /// Every argument can be quoted: the call is printed whole.
    quoted: bool,
    callee_said: &'c str,
    /// The WHERE the call is written in, inside walk brackets.
    where_: Option<At>,
}

/// The refusal of a value handed to a parameter that takes a date, or a date
/// and time, and its fix: the edits around the argument (never of its text)
/// and the callee renamed where another function answers what the old call
/// did (`Date.format` of a date and time is `DateTime.format`). Asked where
/// the old call answered otherwise for a value the type allows
/// (`Keeps::Never`), and where the fix changes whether a WHERE is handed to
/// the module (`changes_pushdown`). The message is `not_taken`'s.
fn taken_value(function: &crate::types::stdlib::Builtin, row: &movement_parser::surface::table::Takes, one: &OneValue, call: &TakesCall<'_>) -> TypedSpelling {
    let (src, at) = (call.src, call.at);
    let arg = &call.args[call.index].value;
    let param = function.param_at(call.index).expect("a parameter that takes");
    // `Date.daysBetween` takes a date in each of its arguments, so which one is said.
    let several = function.params.iter().filter(|p| p.respelled == crate::types::stdlib::Respelled::Takes).count() > 1;
    let taken = Taken {
        callee: call.callee_said,
        of: param.ty.one().expect("a parameter that takes one type"),
        argument: several.then_some(call.index + 1),
        joined_by: "",
        param: None,
        row: Some(row),
        value: None,
    };
    let start = argument_start(src, (call.callee, at), call.args, call.index);
    let rename = row.callee.map(|callee| (call.callee, movement_parser::surface::table::spell(callee)));
    let wrap = |before: &str, after: &str| {
        let start = start?;
        let end = arg.at().end;
        Some(((At { start, end: start }, before.to_string()), (At { start: end, end }, after.to_string())))
    };
    let edits = |before: &str, after: &str| -> Option<Vec<(At, String)>> {
        let mut edits: Vec<(At, String)> = rename.iter().cloned().collect();
        if !(before.is_empty() && after.is_empty()) {
            let (b, a) = wrap(before, after)?;
            edits.extend([b, a]);
        }
        Some(edits)
    };
    let whole = |before: &str, after: &str| {
        let edits = edits(before, after)?;
        call.quoted.then(|| edited(src, at, &edits.iter().map(|(at, text)| (*at, text.as_str())).collect::<Vec<_>>()))
    };
    let (mut message, fix) = not_taken(&taken, one, &whole);
    let fix = fix.and_then(|(before, after, mut safe)| {
        let edits = edits(&before, &after)?;
        let as_edits: Vec<(At, &str)> = edits.iter().map(|(at, text)| (*at, text.as_str())).collect();
        if safe && changes_pushdown(src, call.where_, &as_edits) {
            message.push_str("; inside walk brackets the old call could be run by the module itself, which may read it otherwise, so `listen-fire upgrade --all` applies it");
            safe = false;
        }
        let mut edits = edits.into_iter();
        let (at, text) = edits.next()?;
        Some(TypedFix { at, text, also: edits.map(|(at, text)| movement_parser::surface::Edit { at, text }).collect(), safe })
    });
    TypedSpelling { found: Found::Misuse, at, message, fix, replaces_arity_of: None }
}

/// What a function that reads a value as `to` says of one of another type
/// (`converted`): the value itself where it is already `to`, its fix the
/// call removed; the call of its type's successor; or what the call did
/// with it. An older spelling of the function is the parser's finding at
/// its name, which this says in its place.
fn converted_value(function: &crate::types::stdlib::Builtin, (to, said): (MemberType, Converted), one: &OneValue, call: &AsWritten<'_>) -> TypedSpelling {
    let src = call.src;
    let OneValue::Of { of, .. } = *one else { unreachable!("converted reads one value of a type") };
    let callee = movement_parser::surface::table::spell(function.name);
    let reads = match function.params.first().map(|p| p.ty) {
        Some(crate::types::stdlib::ParamType::Text) => format!("reads {} out of text", to.one()),
        Some(param) => format!("takes {}", crate::types::stdlib::describe_param_type(param)),
        None => String::new(),
    };
    let written = src.text(call.callee.start, call.callee.end);
    let (found, at, lead) = if written == callee {
        (Found::Misuse, call.at, format!("{callee} {reads}"))
    } else {
        // Inside walk brackets the walk word's finding is at its name
        // alone; outside them, at the whole call.
        let found_at = if call.in_brackets { call.callee } else { call.at };
        (Found::Respell, found_at, format!("the retired spelling `{written}` is written `{callee}`, which {reads}"))
    };
    let quoted = quotable(call.arg, src);
    let (message, fix) = match said {
        Converted::Unread(did) => (format!("{lead}, and this is {}, which it {did}", of.one()), None),
        Converted::Now(successor) if successor.now == Now::Itself => {
            let write = quoted.as_deref().map_or_else(|| "write the value alone".to_string(), |x| format!("write `{x}`"));
            let mut message = format!("{lead}, and this is already {}: {write}", of.one());
            let mut safe = true;
            if let Some(change) = successor.keeps.change() {
                message.push_str(&format!("; {change}"));
                safe = false;
            }
            let fix = unwrapped(src, (call.callee, call.at), call.arg).map(|edits| {
                let as_edits: Vec<(At, &str)> = edits.iter().map(|(at, text)| (*at, text.as_str())).collect();
                if safe && changes_pushdown(src, call.where_, &as_edits) {
                    message.push_str(&format!("; inside walk brackets {} alone may be filtered by the module itself, which may compare it otherwise, so `listen-fire upgrade --all` applies it", of.the()));
                    safe = false;
                }
                let mut edits = edits.into_iter();
                let (at, text) = edits.next().expect("an edit");
                TypedFix { at, text, also: edits.map(|(at, text)| movement_parser::surface::Edit { at, text }).collect(), safe }
            });
            (message, fix)
        }
        Converted::Now(successor) => {
            let write = quoted.as_deref().map_or_else(|| format!("write it with {}", successor.now.named()), |x| format!("write `{}`", successor.now.over(x)));
            (format!("{lead}, and this is {}: {write}", of.one()), None)
        }
    };
    TypedSpelling { found, at, message, fix, replaces_arity_of: None }
}

/// A call as written, and its one argument.
struct AsWritten<'a> {
    src: &'a Utf16,
    at: At,
    callee: At,
    arg: &'a MExpr,
    in_brackets: bool,
    /// The WHERE the call is written in, inside walk brackets.
    where_: Option<At>,
}

/// The retired `Text.from(x)`, by what `x` is: where its type has a text
/// (`table::as_text`), that, the call's parentheses kept where `x` is no
/// primary expression; otherwise what is true of it, and for a value the
/// checker cannot type the text of each type it may hold.
fn retired_value(retirement: &Retirement, one: &OneValue, call: &AsWritten<'_>) -> Option<TypedSpelling> {
    let src = call.src;
    let written = src.text(call.callee.start, call.callee.end);
    let quoted = quotable(call.arg, src);
    let respell = |message: String, fix: Option<TypedFix>| Some(TypedSpelling { found: Found::Respell, at: call.at, message, fix, replaces_arity_of: None });
    // A value the checker cannot type is given the successor of the type
    // the row names for it, only when asked.
    let untyped = retirement.untyped.as_ref().filter(|_| *one == OneValue::Untyped);
    let (of, kept) = match (one, untyped) {
        (OneValue::Of { of, kept, .. }, _) => (*of, *kept),
        (_, Some(untyped)) => (untyped.as_, None),
        _ => {
            if *one == OneValue::Nothing {
                return None;
            }
            // A JSON value gets no conversion: the opaque value rule refuses it,
            // as it does in every function, and says all there is to say.
            if *one == OneValue::Json {
                return Some(TypedSpelling { found: Found::Withdrawn, at: call.at, message: String::new(), fix: None, replaces_arity_of: None });
            }
            let explained = crate::families::members::value_explained(one, interpolable(call.arg, src).as_deref());
            return respell(format!("the retired spelling `{written}` is {}, and {explained}", retirement.replaced_by()), None);
        }
    };
    let Some(successor) = retirement.successor(of) else {
        let did = retirement.unread(of)?;
        return respell(format!("the retired spelling `{written}` of {} {did}", of.one()), None);
    };
    parentheses(src, call.callee, call.at)?;
    let edits: Vec<(At, String)> = match successor.now {
        Now::Function(f) => vec![(call.callee, movement_parser::surface::table::spell(f))],
        // After the argument (its end is the call's even where the check
        // hoisted it), so a call over lines closes as it was written.
        Now::FunctionThen(f, then) => vec![(call.callee, movement_parser::surface::table::spell(f)), (At { start: call.arg.at().end, end: call.arg.at().end }, format!(", {then}"))],
        // The inner call opens where the callee was and closes after the
        // argument, inside the call's own parentheses.
        Now::FunctionOf(outer, inner) => {
            let (spell, end) = (movement_parser::surface::table::spell, call.arg.at().end);
            vec![(call.callee, format!("{}({}", spell(outer), spell(inner))), (At { start: end, end }, ")".to_string())]
        }
        Now::Itself => unwrapped(src, (call.callee, call.at), call.arg)?,
    };
    let printed = quoted.as_ref().map(|_| edited(src, call.at, &edits.iter().map(|(at, text)| (*at, text.as_str())).collect::<Vec<_>>()));
    let kept = kept.filter(|_| successor.now == Now::Itself);
    let of_what = kept.map_or_else(|| of.one(), |kept| kept.one());
    let (mut message, mut safe) = match untyped {
        Some(untyped) => {
            let now = printed.as_deref().map_or_else(|| successor.now.named(), |call| format!("`{call}`"));
            (format!("the retired spelling `{written}` cannot tell what this value is: {now} reads text as before, and may be absent; {}, so `listen-fire upgrade --all` applies it", untyped.did), false)
        }
        None => successor_said(&written, &format!("of {of_what}"), successor, printed.as_deref()),
    };
    // An option or an owned value read as itself keeps its type, where the
    // old call's text was plain text: asked.
    if let Some(kept) = kept {
        let interpolated = match quoted.as_deref().filter(|value| !value.contains('"')) {
            Some(value) => format!("`\"${{{value}}}\"`"),
            None => "interpolation (`\"${…}\"`)".to_string(),
        };
        message.push_str(&format!(
            "; the value keeps its type, so it is then refused {}, and {interpolated} writes it as plain text (an absent value as empty text); `listen-fire upgrade --all` applies it",
            kept.refused()
        ));
        safe = false;
    }
    // A field read alone inside walk brackets can be handed to the module
    // that lists the records, which may compare it as the run does not; a
    // call never is (`walks::is_pure_predicate`): asked where the fix
    // changes whether the WHERE is handed to it.
    let as_edits: Vec<(At, &str)> = edits.iter().map(|(at, text)| (*at, text.as_str())).collect();
    if safe && changes_pushdown(src, call.where_, &as_edits) {
        message.push_str(&format!("; inside walk brackets the field alone may be filtered by the module itself, which can compare {} otherwise, so `listen-fire upgrade --all` applies it", of.plural()));
        safe = false;
    }
    let mut edits = edits.into_iter();
    let (at, text) = edits.next()?;
    let also = edits.map(|(at, text)| movement_parser::surface::Edit { at, text }).collect();
    respell(message, Some(TypedFix { at, text, also, safe }))
}

/// A parameter that takes one type, for what a message says of a value
/// handed to it: the callee as the table spells it, what it takes ("text",
/// "a date"), the argument's position where it takes that in every argument
/// (`Text.concat`, `Date.daysBetween`), what a list is joined by, and the
/// closure parameter a remedy that maps a list may take (`None` where none
/// can be written).
pub struct Taken<'t> {
    pub callee: &'t str,
    /// The one type it takes.
    pub of: MemberType,
    pub argument: Option<usize>,
    pub joined_by: &'t str,
    pub param: Option<&'static str>,
    /// Where it takes a date or a date and time (`Respelled::Takes`): the
    /// row that says what a value of another type is written as. Where it
    /// takes text, none: each type's own text says it (`table::as_text`).
    pub row: Option<&'t movement_parser::surface::table::Takes>,
    /// The value as written, where it can be quoted: what a remedy written
    /// in place of the whole call holds (`Boolean.toText`'s).
    pub value: Option<&'t str>,
}

/// What a message says of a value handed to a parameter that takes one type,
/// and the fix where its type has a rewrite (what goes before and after the
/// value, and whether unasked): the text of a type for a parameter that
/// takes text, the same text the retired `Text.from` of it is now
/// (`table::as_text`); the function's own row for a parameter that takes a
/// date or a date and time (`taken.row`). `whole` writes the call with the
/// value between two texts, `None` where it cannot be quoted. A list is
/// joined by `taken.joined_by` (its members written as text first), a record
/// written out with `Json.stringify`.
pub fn not_taken(taken: &Taken<'_>, one: &OneValue, whole: &dyn Fn(&str, &str) -> Option<String>) -> (String, Option<(String, String, bool)>) {
    let (callee, joined_by, takes) = (taken.callee, taken.joined_by, taken.of.one());
    let refused = match (taken.argument, one) {
        (None, OneValue::Untyped) => format!("{callee} takes {takes}, and the checker cannot tell what this is"),
        (Some(n), OneValue::Untyped) => format!("{callee} takes {takes} in every argument, and the checker cannot tell what argument {n} is"),
        (None, _) => format!("{callee} takes {takes}, and this is {}", one.described()),
        (Some(n), _) => format!("{callee} takes {takes} in every argument, and argument {n} is {}", one.described()),
    };
    let remedy = |what: &str, around: Option<(String, String)>| match around.and_then(|(before, after)| whole(&before, &after)) {
        Some(call) => format!("{refused}: {what} — `{call}`"),
        None => refused.clone(),
    };
    match one {
        OneValue::Of { of, .. } => {
            let successor = taken.row.map_or_else(|| movement_parser::surface::table::as_text(*of), |row| &row.successor);
            let (before, after) = successor.now.around();
            let change = successor.keeps.change();
            // The call itself is the remedy where only its callee changes.
            let renamed = taken.row.and_then(|row| row.callee).filter(|_| successor.now == Now::Itself);
            let first = match taken.row {
                None => "write it as text first".to_string(),
                Some(_) if *of == MemberType::Text => "read it first".to_string(),
                Some(_) => format!("write it as {takes} first"),
            };
            let message = match (whole(&before, &after), renamed) {
                (Some(call), Some(_)) => format!("{refused}: write `{call}`"),
                (None, Some(callee)) => format!("{refused}: write it with `{}`", movement_parser::surface::table::spell(callee)),
                (Some(call), None) => format!("{refused}: {first} — `{call}`"),
                (None, None) => {
                    // Where the call is renamed too, the rename is said too.
                    let and_call = taken.row.and_then(|row| row.callee).map(|callee| format!(", and call `{}`", movement_parser::surface::table::spell(callee))).unwrap_or_default();
                    format!("{refused}: {first}, with {}{and_call}", successor.now.named())
                }
            };
            match change {
                Some(change) => (format!("{message}; {change}"), Some((before, after, false))),
                None => (message, Some((before, after, true))),
            }
        }
        OneValue::List(members) => {
            let join = movement_parser::surface::table::spell("JOIN");
            let each = match members.kind {
                MemberKind::Of(MemberType::Text) => Some(String::new()),
                MemberKind::Of(of) => taken.param.map(|x| movement_parser::surface::table::as_text(of).now.over(x)),
                _ => None,
            };
            let around = each.map(|each| match (each.is_empty(), taken.param) {
                (false, Some(x)) => (format!("{join}(map("), format!(", ({x}) => {each}), {joined_by})")),
                _ => (format!("{join}("), format!(", {joined_by})")),
            });
            (remedy("join it first", around), None)
        }
        // `Json.stringify` writes out a dict, and a record only where the
        // program spells its fields out (families::records): a record from
        // a module is written out as a dict of the fields it should hold.
        OneValue::Record { dict: true } => {
            let stringify = movement_parser::surface::table::spell("TEXT.SERIALISE");
            (remedy("write it out first", Some((format!("{stringify}("), ")".to_string()))), None)
        }
        OneValue::Record { dict: false } => {
            let stringify = movement_parser::surface::table::spell("TEXT.SERIALISE");
            (format!("{refused}: write out the fields it should hold first, with `{stringify}` of a dict of them"), None)
        }
        // Read into the type first; text is written out by interpolation,
        // which every plain value is. No function reads a value as a
        // boolean: its text is written in place of the call. Never a fix:
        // what the value holds is known only at run time.
        OneValue::Untyped => {
            let interpolated = "which writes an absent value as empty text";
            let said = match (untyped_read(taken.of), crate::families::members::parse_of(taken.of)) {
                (Some((before, after)), Some(parse)) => match whole(&before, &after) {
                    Some(call) => format!("{refused}: read it first — `{call}`"),
                    None => format!("{refused}: read it first, with `{parse}`"),
                },
                (Some((before, after)), None) => match whole(&before, &after) {
                    Some(call) => format!("{refused}: write it as text first — `{call}`, {interpolated}"),
                    None => format!("{refused}: write it as text first, with interpolation (`\"${{…}}\"`), {interpolated}"),
                },
                (None, _) => {
                    let instead = "no function reads a value as a boolean, so write its text with interpolation in place of the call";
                    match taken.value {
                        Some(value) => format!("{refused}: {instead} — `\"${{{value}}}\"`, {interpolated}"),
                        None => format!("{refused}: {instead} (`\"${{…}}\"`), {interpolated}"),
                    }
                }
            };
            (said, None)
        }
        OneValue::Other(_) | OneValue::Json | OneValue::Nothing => (refused, None),
    }
}

/// What a retired spelling is now where one successor takes what it reads
/// (`of`: "of a list of numbers", "by a function that answers numbers"):
/// the message, and whether the old call answered alike, so that its fix is
/// applied unasked. `call` is the whole call as it is now written, where
/// more than its name changes (`SORT(xs, DESC)`). Every retired spelling's
/// rename is said here.
pub fn successor_said(written: &str, of: &str, successor: &Successor, call: Option<&str>) -> (String, bool) {
    let now = match (call, successor.now) {
        (Some(call), _) => format!("is written `{call}`"),
        (None, Now::Itself) => format!("is {}", successor.now.named()),
        (None, now) => format!("is written {}", now.named()),
    };
    let said = format!("the retired spelling `{written}` {of} {now}");
    match (successor.keeps.change(), successor.keeps.also()) {
        (Some(change), _) => (format!("{said}; {change}"), false),
        (None, Some(also)) => (format!("{said}; {also}"), true),
        (None, None) => (said, true),
    }
}

/// A retired call as written: the text it was read from, the call and its
/// callee, the callee as written, and its list as written where a remedy
/// can be written from it (not inside walk brackets, where no remedy's
/// closure can be written, nor where the list is a call the check has
/// moved out of it).
struct Call<'c> {
    src: &'c Utf16,
    at: At,
    callee: At,
    written: &'c str,
    list: Option<String>,
}

/// A list as written, for a remedy: `None` where the check has moved it out
/// of the call (a nested call, whose place holds its name).
fn list_as_written(list: &MExpr, src: &Utf16) -> Option<String> {
    match list {
        MExpr::Name { name, .. } if crate::families::calls::is_nested_call_name(&name.text) => None,
        _ => Some(src.text(list.at().start, list.at().end)),
    }
}

impl Call<'_> {
    /// The fix that renames its callee `now`, with `also`'s edits (a
    /// retired sort's arguments), and the call it writes, where `also`
    /// changes more than the name.
    fn renamed(&self, now: &str, also: &[movement_parser::surface::Edit], safe: bool) -> (TypedFix, Option<String>) {
        let fix = TypedFix { at: self.callee, text: now.to_string(), also: also.to_vec(), safe };
        if also.is_empty() {
            return (fix, None);
        }
        let mut edits: Vec<(At, &str)> = std::iter::once((self.callee, now)).chain(also.iter().map(|e| (e.at, e.text.as_str()))).collect();
        edits.sort_by_key(|(at, _)| std::cmp::Reverse(at.start));
        let mut units = self.src.units()[self.at.start..self.at.end].to_vec();
        for (at, text) in edits {
            units.splice(at.start - self.at.start..at.end - self.at.start, text.encode_utf16());
        }
        (fix, Some(String::from_utf16_lossy(&units)))
    }
}

/// A retired fold's refusal, from what its list's members are: where a
/// successor takes them (`RETIREMENTS`), a rename of the callee alone, safe
/// where it answers what the old call did; otherwise what is true of them,
/// with the remedy by hand where this release has one: for each successor
/// where there are several and the members are unknown. `sort`: a retired
/// sort's arguments, which its fix writes as the typed sorts take them
/// (`SORT(xs, DESC)` is `Number.sort(xs, { order: "desc" })`).
fn retired_fold(retirement: &Retirement, members: &Members, call: &Call<'_>, sort: Option<&SortArguments<'_>>) -> Option<TypedSpelling> {
    let respell = |message: String, fix: Option<TypedFix>| Some(TypedSpelling { found: Found::Respell, at: call.at, message, fix, replaces_arity_of: None });
    let successor = match members.kind {
        // An empty list is every successor's empty answer.
        MemberKind::Nothing => retirement.successors.first(),
        MemberKind::Of(of) => retirement.successor(of),
        MemberKind::Other(_) | MemberKind::Unknown | MemberKind::Untyped => None,
    };
    if let Some(successor) = successor {
        let now = movement_parser::surface::table::spell(successor.now.function()?);
        let (fix, whole) = call.renamed(&now, sort.map_or(&[], |s| s.edits.as_slice()), true);
        let (message, safe) = successor_said(call.written, &format!("of {}", successor.members.list()), successor, whole.as_deref());
        return respell(message, Some(TypedFix { safe, ..fix }));
    }
    // Each successor is offered over the list as written, with the
    // settings after it.
    let then = sort.and_then(|s| s.settings.clone());
    let each: Vec<Conversion> = retirement.successors.iter().filter_map(|s| Some(Conversion { then: then.clone(), ..Conversion::to(s.members, Some(movement_parser::surface::table::spell(s.now.function()?))) })).collect();
    let explained = crate::families::members::explained(members, &each, call.list.as_deref(), retirement.over_text);
    respell(format!("the retired spelling `{}` is {}, and {explained}", call.written, retirement.replaced_by()), None)
}

/// The retired sort by the older field key (``SORT(rows, `score`, DESC)``),
/// from what that field answers for each member: as `retired_fold`, its key
/// written as a function.
fn retired_by_field(retirement: &Retirement, answers: Option<ValueKind>, call: &Call<'_>, sort: &SortArguments<'_>) -> Option<TypedSpelling> {
    let Some(ValueKind::List(answers)) = answers else { return None };
    let written_sort = sort.key.as_ref().zip(call.list.as_deref()).map(|(key, list)| WrittenSort { list, key: WrittenKey::Closure { param: key.param, answers: &key.answers }, settings: sort.settings.as_deref() });
    let mut renamed = None;
    let (message, fix) = retired_by_key(retirement, &answers, call.written, KeyWritten::Field, |now| {
        let (fix, whole) = call.renamed(now, &sort.edits, true);
        renamed = Some(fix);
        whole.map_or(Rewrite::Unwritten, Rewrite::Whole)
    }, written_sort.as_ref());
    let fix = fix.zip(renamed).map(|(keyed, fix)| TypedFix { safe: keyed.safe, ..fix });
    Some(TypedSpelling { found: Found::Respell, at: call.at, message, fix, replaces_arity_of: None })
}

/// How a retired call is written as its successor (`now`).
pub enum Rewrite {
    /// Its callee renamed, to this: its arguments are written as the
    /// successor takes them.
    Callee(String),
    /// The whole call, this text.
    Whole(String),
    /// No call can be written from it (a key whose function is not written
    /// as one expression): the message alone.
    Unwritten,
}

/// What a retired call is rewritten to, and whether unasked.
pub struct KeyedFix {
    pub rewrite: Rewrite,
    pub safe: bool,
}

/// How a retired sort's key is written.
#[derive(Clone, Copy)]
pub enum KeyWritten {
    /// `sort(rows, (r) => r.score)`.
    Function,
    /// The older field key, ``SORT(rows, `score`)``.
    Field,
}

impl KeyWritten {
    fn one(self) -> &'static str {
        match self {
            KeyWritten::Function => "a function",
            KeyWritten::Field => "a key",
        }
    }

    fn its(self) -> &'static str {
        match self {
            KeyWritten::Function => "its function",
            KeyWritten::Field => "its key",
        }
    }
}

/// The retired sort by a key (`by`), from what the key answers for each member: the sort of that
/// type, the call written by `rewrite` from its name, applied unasked where
/// the old text comparison orders it alike; otherwise what is true of the
/// key, with the key converted for each successor where the checker cannot
/// type it (`written_sort`, where a remedy can be written).
pub fn retired_by_key(retirement: &Retirement, answers: &Members, written: &str, by: KeyWritten, rewrite: impl FnOnce(&str) -> Rewrite, written_sort: Option<&WrittenSort<'_>>) -> (String, Option<KeyedFix>) {
    // A sort's every successor is a function.
    let successor = match answers.kind {
        MemberKind::Of(of) => retirement.successor(of).filter(|s| s.now.function().is_some()),
        _ => None,
    };
    let Some(successor) = successor else {
        let takes: Vec<_> = retirement.successors.iter().map(|s| s.members).collect();
        let explained = crate::families::members::key_explained(answers, &takes, written_sort);
        return (format!("the retired spelling `{written}` is replaced by {}, the sort of what {} answers, and {explained}", retirement.named(), by.its()), None);
    };
    let rewrite = rewrite(&movement_parser::surface::table::spell(successor.now.function().unwrap_or_default()));
    let call = match &rewrite {
        Rewrite::Whole(text) => Some(text.as_str()),
        Rewrite::Callee(_) | Rewrite::Unwritten => None,
    };
    let (message, safe) = successor_said(written, &format!("by {} that answers {}", by.one(), successor.members.plural()), successor, call);
    let fix = (!matches!(rewrite, Rewrite::Unwritten)).then_some(KeyedFix { rewrite, safe });
    (message, fix)
}

/// `at` is the whole text, or the whole of its sole parentheses (an `if`
/// condition): a rewrite there needs none of its own (the parser's rule).
fn whole(src: &Utf16, at: At) -> bool {
    let before = src.text(0, at.start);
    let after = src.text(at.end, src.len());
    let (before, after) = (before.trim(), after.trim());
    (before.is_empty() && after.is_empty()) || (before == "(" && after == ")")
}

pub fn span_key(span: &Span) -> (usize, usize, usize, usize) {
    (span.start.line, span.start.col, span.end.line, span.end.col)
}

impl Checker<'_> {
    /// `checkTypedSpelling`: the parser's fix for an old
    /// spelling of a list's length, membership or presence rewritten, and a
    /// current-spelling call given the wrong kind refused, in a slot or a
    /// block head (read through its probe, `raw`). `parsed` is the text
    /// `tree` was parsed from (what it lowers against).
    /// `head` is the walk a block head is and which of its WHEREs the host
    /// judges (`Names::head`).
    pub fn check_typed_spelling(&mut self, tree: &MExpr, (raw, parsed): (&str, &str), place: TreeAt, scope: ScopeId, head: Option<(*const MExpr, crate::families::calls::JudgedHops)>) {
        if self.type_only > 0 {
            return;
        }
        let found = {
            let env = self.typing_env(scope);
            // A field read off the hop's record, typed as the walk read to
            // the hop for the field, is the field of the record it lands on.
            let infer = |typing: &mut Typing, lowered: &movement_parser::lowering::expression::Expression, one_record: bool| {
                let ty = typing.infer(lowered);
                let movement_parser::lowering::expression::Expression::Traverse { steps, expression, .. } = lowered else { return ty };
                match (one_record && !steps.is_empty(), typing.walk_destination_of(lowered).cloned(), crate::types::infer::walked_field(expression)) {
                    (true, Some(landed), Some(field)) => typing.read_property(Some(&landed), field),
                    _ => ty,
                }
            };
            let mut kind_of = |e: &MExpr, reading: Reading, one_record: bool| -> Option<ValueKind> {
                if let (Reading::KeyOfEach, MExpr::Member { object, property, .. }) = (reading, e) {
                    use crate::families::members::{MemberKind, Members};
                    let untyped = Some(ValueKind::List(Members { kind: MemberKind::Untyped, may_be_absent: false, }));
                    let lowered = movement_parser::lowering::lower_expression(object, parsed).ok()?;
                    let mut typing = Typing::new(&env, place.span_of(tree.at()));
                    let ty = infer(&mut typing, &lowered, one_record);
                    // Reads a type only: the slot's own check and walk judge this expression's plugin calls.
                    typing.drop_plugin_calls();
                    let Some(ty) = ty else { return untyped };
                    // As the field reads off one member (`r.score`, its type a
                    // record, a held record or a record literal's shape).
                    let field = &property.text;
                    let answers = match crate::types::field::collection_element_of(&ty).as_ref().map(strip_absent) {
                        Some(Ty::Record(Some(record))) => typing.read_property(Some(record), field),
                        Some(Ty::HeldRecord(held)) => typing.read_property(Some(&held.position), field),
                        Some(Ty::Dict { shape: Some(shape), .. }) => shape.get(field.as_str()).cloned().flatten(),
                        Some(Ty::Dict { of, shape: None }) => Some((**of).clone()),
                        Some(Ty::Json) => return untyped,
                        None if matches!(strip_absent(&ty), Ty::Json) => return untyped,
                        _ => return None,
                    };
                    return answers.map(|t| ValueKind::List(crate::families::members::member_of(&t)));
                }
                let lowered = movement_parser::lowering::lower_expression(e, parsed).ok()?;
                let mut typing = Typing::new(&env, place.span_of(tree.at()));
                let ty = infer(&mut typing, &lowered, one_record).map(|ty| crate::types::field::unbranded(&ty));
                // Reads a type only: the slot's own check and walk judge this expression's plugin calls.
                typing.drop_plugin_calls();
                let members = || crate::families::members::members_of(&lowered, ty.as_ref()).map(ValueKind::List);
                let over_records = typing.walk_holds_of(&lowered) == Some(crate::types::field::WalkHolds::Many);
                let joined = |members: crate::families::members::Members| {
                    let member = ty.as_ref().and_then(crate::types::field::collection_element_of);
                    let each_interpolated = member.as_ref().is_none_or(|m| !crate::families::values::refused_in_text(Some(m)) && !crate::types::field::may_be_list(m));
                    let may_be_absent = crate::types::field::is_maybe_absent(ty.as_ref());
                    let in_no_order = crate::types::field::collection_order_of(ty.as_ref()) == crate::types::field::CollectionOrder::Unordered;
                    ValueKind::Joined { members, may_be_absent, in_no_order, each_interpolated, over_records }
                };
                let members_of = || crate::families::members::members_of(&lowered, ty.as_ref());
                match reading {
                    Reading::Members => members(),
                    // Read above, off a field read.
                    Reading::KeyOfEach => None,
                    Reading::One => crate::families::members::one_value_handed_on(&env, &lowered, ty.as_ref(), typing.diagnostics.iter().any(|d| d.severity.is_none())).map(ValueKind::One),
                    Reading::Part if crate::families::values::refused_in_text(ty.as_ref()) => None,
                    Reading::Part if crate::families::members::is_list_value(&lowered, ty.as_ref()) => members_of().map(joined),
                    Reading::Part => match ty.as_ref() {
                        Some(ty) if crate::types::field::may_be_list(ty) => Some(ValueKind::MayBeList(crate::types::field::spell_type(strip_absent(ty)))),
                        _ => Some(ValueKind::One(crate::families::members::one_value(&lowered, ty.as_ref()))),
                    },
                    // A list that reads a name nothing binds, or is itself refused, is refused once, where it is.
                    Reading::JoinedMembers if ty.is_none() && (crate::families::members::reads_an_unbound_name(&lowered, &env) || typing.diagnostics.iter().any(|d| d.severity.is_none())) => None,
                    Reading::JoinedMembers => {
                        let member = ty.as_ref().map(crate::types::field::unwrap_list);
                        if crate::families::values::refused_as_value(member.as_ref()) {
                            return None;
                        }
                        members_of().map(joined)
                    }
                    // A length or a membership reads a list as a list, text as
                    // text; a round's places, a number that is never absent.
                    Reading::Value if matches!(ty, Some(Ty::Number)) => Some(ValueKind::Number),
                    Reading::Value if crate::families::members::is_list_value(&lowered, ty.as_ref()) => members(),
                    Reading::Value => match ty.as_ref().map(strip_absent) {
                        Some(Ty::Text | Ty::Owned(_) | Ty::Enum { .. }) => Some(ValueKind::Text),
                        _ => None,
                    },
                }
            };
            let builtin = |written: &str| matches!(self.resolve_callee(written, scope), Callee::Builtin { .. });
            let bound = |name: &str| self.binds(scope, name);
            let hoisted = |name: &str| self.nested_call_texts.borrow().get(name).cloned();
            typed_spellings(tree, raw, &mut kind_of, &Names { builtin: &builtin, bound: &bound, head, hoisted: &hoisted })
        };
        for f in found {
            let span = place.extent_of(f.at).unwrap_or_else(|| place.span_of(f.at));
            let fix = f.fix.and_then(|fix| {
                let mut edits = vec![serde_json::json!({ "span": place.extent_of(fix.at)?, "text": fix.text })];
                for also in &fix.also {
                    edits.push(serde_json::json!({ "span": place.extent_of(also.at)?, "text": also.text }));
                }
                let edits = serde_json::Value::Array(edits);
                Some(if fix.safe { serde_json::json!({ "edits": edits, "safe": true }) } else { serde_json::json!({ "edits": edits }) })
            });
            if let Some(call) = f.replaces_arity_of {
                self.arity_replaced.insert(place.call_key(call));
            }
            match f.found {
                Found::Respell => {
                    self.respelled.insert(span_key(&span), Respelled::Said { message: f.message, fix });
                }
                Found::Withdrawn => {
                    self.respelled.insert(span_key(&span), Respelled::Withdrawn { tree: place.tree_span() });
                }
                Found::Covered => {
                    self.respelled.insert(span_key(&span), Respelled::Covered);
                }
                Found::Misuse => self.push(Diagnostic { fix, ..Diagnostic::error(codes::BUILTIN_ARG_TYPE, f.message, span) }),
                Found::OldShape => self.push(Diagnostic { fix, ..Diagnostic::error(codes::V5_SPELLING, f.message, span) }),
                Found::ListPart => self.push(Diagnostic { fix, ..Diagnostic::error(codes::TEXT_PART_LIST, f.message, span) }),
            }
        }
    }

    /// A slot the lowering refused for an `exists(…)` of a value that is no
    /// walk nor a read (`exists(Text.split(t, ","))`): where that value is a
    /// list, which is never absent, the refusal is said once, as
    /// MOV_LIST_NEVER_ABSENT naming the count to test (`count(xs) > 0`,
    /// `count(xs) == 0` under a `!`), and the parser's retirement, whose
    /// `… != null` the check would refuse, is withdrawn. True when the slot's
    /// refusal is said so.
    pub fn refuse_exists_of_list(&mut self, slot: &movement_parser::ast::ExprSlot, scope: ScopeId) -> bool {
        let Ok(tree) = movement_parser::expr::parse_expression(&slot.raw) else { return false };
        fn asked<'t>(e: &'t MExpr, negated: bool, into: &mut Vec<(&'t MExpr, At, bool)>) {
            let call = match e {
                MExpr::Exists { operand, at } => Some((operand.as_ref(), *at)),
                MExpr::Call { callee, args, at } if args.len() == 1 && matches!(callee.as_ref(), MExpr::Name { name, .. } if name.text.eq_ignore_ascii_case("exists")) => Some((&args[0].value, *at)),
                _ => None,
            };
            if let Some((arg, at)) = call
                && !matches!(arg, MExpr::Path { .. } | MExpr::Where { .. } | MExpr::Name { .. } | MExpr::Member { .. })
            {
                into.push((arg, at, negated));
                return;
            }
            let not = matches!(e, MExpr::Unary { op: movement_parser::tree::UnaryOp::Not, .. });
            for child in expression_children(e) {
                asked(child, not, into);
            }
        }
        let mut found = Vec::new();
        asked(&tree, false, &mut found);
        let place = TreeAt::Slot(slot);
        let src = Utf16::new(&slot.raw);
        let mut refusals = Vec::new();
        {
            let env = self.typing_env(scope);
            for (arg, at, negated) in found {
                let Ok(lowered) = movement_parser::lowering::lower_expression(arg, &slot.raw) else { continue };
                let mut typing = Typing::new(&env, place.span_of(at));
                let Some(ty) = typing.infer(&lowered) else { continue };
                if !crate::types::field::is_list_never_absent(&ty) {
                    continue;
                }
                let written = src.text(arg.at().start, arg.at().end);
                let asked = crate::diagnostic::NeverAbsentAsk::NullTest { always_true: !negated };
                let message = crate::families::values::never_absent_message(asked, Some(&written), true);
                let span = place.extent_of(at).unwrap_or_else(|| place.span_of(at));
                refusals.push((span, message));
            }
        }
        if refusals.is_empty() {
            return false;
        }
        for (span, message) in refusals {
            self.respelled.insert(span_key(&span), Respelled::Covered);
            self.push(Diagnostic::error(codes::LIST_NEVER_ABSENT, message, span));
        }
        true
    }

    /// Whether `name` is bound in `scope`, here or further down.
    pub fn binds(&self, scope: ScopeId, name: &str) -> bool {
        matches!(self.scopes.resolve(scope, name), crate::scope::Resolution::Found(_) | crate::scope::Resolution::Pending)
    }

    /// A parser finding of the file at `path` (none for the root) as a
    /// diagnostic: a typed respelling at its span gives the message and fix
    /// the type decides.
    pub fn spelling_diagnostic(&self, finding: &movement_parser::surface::SpellingFinding, path: Option<&str>) -> Diagnostic {
        match self.respelled.get(&span_key(&finding.span)) {
            Some(Respelled::Said { message, fix }) if finding.code == movement_parser::surface::SPELLING_CODE => {
                let mut fix = fix.clone();
                if self.binds_what_a_fix_must_not_meet(finding, path)
                    && let Some(fix) = fix.as_mut().and_then(|f| f.as_object_mut())
                {
                    fix.remove("safe");
                }
                Diagnostic { fix, ..Diagnostic::error(&finding.code, message.clone(), finding.span) }
            }
            _ => crate::diagnostic::of_spelling(&self.settled_spelling(finding, path)),
        }
    }
}

/// A typed respelling of the parser's finding at a span.
#[derive(Clone)]
pub enum Respelled {
    /// The finding takes this message and fix.
    Said { message: String, fix: Option<serde_json::Value> },
    /// Another rule refuses the call (`Found::Withdrawn`), in the tree at
    /// `tree`: the finding is withdrawn once that rule has said so there.
    Withdrawn { tree: Span },
    /// The walk field finding covers the test (`Found::Covered`): withdrawn.
    Covered,
}

impl Respelled {
    /// Whether the finding is withdrawn: the opaque value rule has reported
    /// in the tree of the call (`reported` are the diagnostics of the file).
    /// Checked against what was raised, not assumed, so a place the rule
    /// does not read (a write target's WHERE) keeps the retirement and a
    /// retired call never passes unsaid.
    pub fn withdrawn(&self, reported: &[Diagnostic]) -> bool {
        let tree = match self {
            Respelled::Withdrawn { tree } => tree,
            Respelled::Covered => return true,
            Respelled::Said { .. } => return false,
        };
        let within = (tree.start.line, tree.start.col)..=(tree.end.line, tree.end.col);
        reported.iter().any(|d| d.code == codes::JSON_OPAQUE && within.contains(&(d.span.start.line, d.span.start.col)))
    }
}

// ── A walk's fields through its alias (design §2.5) ──
//
// A hop's WHERE and ORDER BY read its record's fields through
// the hop's alias (`c.Name`); a bare name there is a variable from outside the
// walk, as it is everywhere else. The parser reads `c.Name` into the bare
// field the canonical tree has always held, marked as only ever the field
// (`MExpr::Name::field`), so a name the source writes bare that the scope
// does not bind is the old spelling of a field: refused, its fix the alias
// read, with an alias added to a hop that has none. A postfix `walk WHERE p`
// moves into the last hop.

/// A walk-field finding: where, the message, and the fix's edits (offsets
/// into the slot's text).
pub struct WalkField {
    pub at: At,
    pub message: String,
    pub edits: Vec<(At, String)>,
    /// The fix keeps the meaning: an alias read for a name the scope does not
    /// bind is the field the bare name read. Moving a postfix WHERE into the
    /// hop is not proved to.
    pub safe: bool,
}

/// Every bare field in `tree`'s walks, `binds` telling whether a name is no
/// field: a variable the scope binds, or a name the hop's type is known not
/// to carry (the typing reports that one as an unknown name).
pub fn walk_fields(tree: &MExpr, raw: &str, binds: &dyn Fn(&str) -> bool) -> Vec<WalkField> {
    let src = Utf16::new(raw);
    let mut out = Vec::new();
    walk_visit(tree, &[], &src, binds, &mut out);
    out
}

fn walk_visit(e: &MExpr, aliases: &[String], src: &Utf16, binds: &dyn Fn(&str) -> bool, out: &mut Vec<WalkField>) {
    let mut here: Vec<String> = aliases.to_vec();
    if let MExpr::Path { hops, .. } = e {
        here.extend(hops.iter().filter_map(|h| h.alias.as_ref().map(|a| a.text.clone())));
        for hop in hops {
            let mut names = Vec::new();
            if let Some(w) = &hop.where_ {
                bare_names(w, &mut names);
            }
            if let Some(order) = &hop.order_by {
                bare_names(&order.key, &mut names);
            }
            let fields: Vec<&movement_parser::tree::Name> = names.into_iter().filter(|n| is_field(n, &here, binds)).collect();
            let Some(first) = fields.first() else { continue };
            let (alias, insert) = alias_of(hop, &here, src, binds);
            let mut edits: Vec<(At, String)> = insert.into_iter().collect();
            edits.extend(fields.iter().map(|n| (n.at, format!("{alias}.{}", src.text(n.at.start, n.at.end)))));
            let written = src.text(first.at.start, first.at.end);
            let message = format!(
                "a walk's field is read through the hop's alias: `{alias}.{written}` (a bare name inside the brackets is a variable from outside the walk)"
            );
            out.push(WalkField { at: first.at, message, edits, safe: true });
        }
    }
    if let MExpr::Where { source, predicate, at } = e
        && let MExpr::Path { hops, .. } = source.as_ref()
        && let Some(last) = hops.last()
    {
        let mut names = Vec::new();
        bare_names(predicate, &mut names);
        let fields: Vec<&movement_parser::tree::Name> = names.into_iter().filter(|n| is_field(n, &here, binds)).collect();
        let simple = last.where_.is_none() && last.order_by.is_none() && last.limit.is_none() && last.config.is_none();
        let message = "a walk's filter is written inside its last hop, its fields through the hop's alias: `-[a:Edge WHERE a.Field …]->`".to_string();
        let edits = if simple {
            let (alias, insert) = alias_of(last, &here, src, binds);
            let mut predicate_text: Vec<(usize, usize, String)> =
                fields.iter().map(|n| (n.at.start, n.at.end, format!("{alias}.{}", src.text(n.at.start, n.at.end)))).collect();
            predicate_text.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
            let p = predicate.at();
            let mut moved: Vec<u16> = src.units()[p.start..p.end].to_vec();
            for (s, e, t) in predicate_text {
                moved.splice(s - p.start..e - p.start, t.encode_utf16());
            }
            let moved = String::from_utf16_lossy(&moved);
            let s = source.at();
            let mut pieces: Vec<(usize, String)> = vec![(last.label.at.end, format!(" WHERE {moved}"))];
            if let Some((at, text)) = insert {
                pieces.push((at.start, text));
            }
            pieces.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
            let mut walk: Vec<u16> = src.units()[s.start..s.end].to_vec();
            for (at, text) in pieces {
                walk.splice(at - s.start..at - s.start, text.encode_utf16());
            }
            vec![(*at, String::from_utf16_lossy(&walk))]
        } else {
            Vec::new()
        };
        out.push(WalkField { at: *at, message, edits, safe: false });
    }
    for child in expression_children(e) {
        walk_visit(child, &here, src, binds, out);
    }
}

/// The names `e` reads bare (not through the hop's alias), outside any walk
/// nested in it (whose hops are read on their own) and never a call's callee.
fn bare_names<'e>(e: &'e MExpr, out: &mut Vec<&'e movement_parser::tree::Name>) {
    match e {
        MExpr::Name { field: true, .. } => {}
        MExpr::Name { name, .. } => out.push(name),
        MExpr::Path { .. } | MExpr::Where { .. } => {}
        // A sort's last `ASC` or `DESC` is its order, as the lowering reads
        // it (`sort(o.Scores, { order: "desc" })` is `SORT(o.Scores, DESC)`).
        MExpr::Call { args, .. } => {
            let order = crate::families::calls::sort_order_of(e);
            args.iter().filter(|a| order.is_none_or(|o| !std::ptr::eq(&a.value, o))).for_each(|a| bare_names(&a.value, out));
        }
        _ => expression_children(e).into_iter().for_each(|c| bare_names(c, out)),
    }
}

/// A name written bare that is no alias, no `edge` and no variable in scope.
fn is_field(name: &movement_parser::tree::Name, aliases: &[String], binds: &dyn Fn(&str) -> bool) -> bool {
    !aliases.contains(&name.text) && !name.text.eq_ignore_ascii_case("edge") && !binds(&name.text)
}

/// The hop's alias, and the edit that adds it when it has none: its label's
/// first letter lower-cased, numbered past any name already taken.
fn alias_of(hop: &movement_parser::tree::Hop, taken: &[String], src: &Utf16, binds: &dyn Fn(&str) -> bool) -> (String, Option<(At, String)>) {
    if let Some(alias) = &hop.alias {
        return (alias.text.clone(), None);
    }
    let stem = hop.label.text.chars().find(|c| c.is_ascii_alphabetic()).map_or("x".to_string(), |c| c.to_ascii_lowercase().to_string());
    let free = |n: &str| !taken.iter().any(|t| t == n) && !binds(n);
    let alias = std::iter::once(stem.clone()).chain((2..).map(|i| format!("{stem}{i}"))).find(|n| free(n)).expect("a free name");
    let open = (hop.at.start..hop.label.at.start).find(|&i| src.units()[i] == b'[' as u16).map_or(hop.label.at.start, |i| i + 1);
    // `[:label` takes the alias before its colon; a hop written without one
    // (`[#linked`) takes the colon too.
    let text = if src.units().get(open) == Some(&(b':' as u16)) { alias.clone() } else { format!("{alias}:") };
    (alias, Some((At { start: open, end: open }, text)))
}

impl Checker<'_> {
    /// `checkWalkFields`: a walk's fields through its alias, in
    /// a slot or a block head (read through its probe, `raw`).
    /// `parsed` is the text `tree` was parsed from (what it lowers against).
    pub fn check_walk_fields(&mut self, tree: &MExpr, (raw, parsed): (&str, &str), place: crate::families::calls::TreeAt, scope: ScopeId) {
        if self.type_only > 0 {
            return;
        }
        // A bare name the hop's type is known not to carry is no field's old
        // spelling: the typing reports it as one unknown name.
        let unknown: IndexMap<String, bool> = {
            let env = self.typing_env(scope);
            movement_parser::lowering::lower_expression(tree, parsed).ok().map_or_else(IndexMap::new, |lowered| {
                let mut typing = Typing::new(&env, place.span_of(tree.at()));
                typing.infer(&lowered);
                // Reads names only: the slot's own check and walk judge this expression's plugin calls.
                typing.drop_plugin_calls();
                typing.bare_walk_names
            })
        };
        let found = {
            let binds = |name: &str| self.binds(scope, name) || unknown.get(name).copied() == Some(true);
            walk_fields(tree, raw, &binds)
        };
        for f in found {
            let span = place.span_of(f.at);
            let edits: Option<Vec<serde_json::Value>> =
                f.edits.iter().map(|(at, text)| place.extent_of(*at).map(|span| serde_json::json!({ "span": span, "text": text }))).collect();
            let fix = edits.filter(|e| !e.is_empty()).map(|edits| if f.safe { serde_json::json!({ "edits": edits, "safe": true }) } else { serde_json::json!({ "edits": edits }) });
            self.push(Diagnostic { fix, ..Diagnostic::error(codes::V5_SPELLING, f.message, span) });
        }
    }
}

// ── Arguments by position (design §2.7) ──

/// A callee's parameters as a call passes them: in order, the last one
/// perhaps optional, and the keys of a record that optional last one takes,
/// which a call written by name may name in its place (a plugin's options).
#[derive(Debug, Clone)]
pub struct ArgOrder {
    pub params: Vec<String>,
    pub last_optional: bool,
    pub options: Vec<String>,
}

impl ArgOrder {
    pub fn of(params: &[crate::types::position::ClosureParam]) -> ArgOrder {
        let last = params.last().filter(|param| param.optional);
        let options = match last.and_then(|param| param.plane.field.as_ref()).map(crate::types::field::strip_absent) {
            Some(crate::types::field::Ty::Dict { shape: Some(shape), .. }) => shape.0.keys().cloned().collect(),
            _ => Vec::new(),
        };
        ArgOrder { params: params.iter().map(|param| param.name.clone()).collect(), last_optional: last.is_some(), options }
    }
}

/// The parser's finding for a call with named arguments, its fix the
/// arguments in the order of the callee's parameters, the keys of an
/// optional last record in a trailing record: kept only for a callee whose
/// parameters the check saw, and without a fix where the names do not match
/// the parameters (the call's own diagnostics say why).
pub fn positional(
    finding: &movement_parser::surface::SpellingFinding,
    named: &movement_parser::surface::NamedCall,
    orders: &std::collections::HashMap<(usize, usize), ArgOrder>,
) -> Option<Diagnostic> {
    let first = named.args.first()?;
    let order = orders.get(&(first.at.line, first.at.col))?;
    let last = order.params.len().checked_sub(1);
    let found: Vec<Option<&movement_parser::surface::NamedArg>> = order.params.iter().map(|p| named.args.iter().find(|a| &a.name == p)).collect();
    // Every parameter is named, but an optional last one, which the keys of its record may stand for.
    let all_named = found.iter().enumerate().all(|(index, arg)| arg.is_some() || (order.last_optional && Some(index) == last));
    let ordered: Vec<&movement_parser::surface::NamedArg> = found.iter().flatten().copied().collect();
    let options: Vec<&movement_parser::surface::NamedArg> = named.args.iter().filter(|a| !order.params.contains(&a.name)).collect();
    let last_named = last.is_some_and(|last| found[last].is_some());
    let settles = options.iter().all(|a| order.options.contains(&a.name)) && (options.is_empty() || !last_named);
    let fix = (all_named && settles && ordered.len() + options.len() == named.args.len()).then(|| {
        let mut texts: Vec<String> = ordered.iter().map(|a| a.text.clone()).collect();
        if !options.is_empty() {
            texts.push(format!("{{ {} }}", options.iter().map(|a| format!("{}: {}", a.name, a.text)).collect::<Vec<_>>().join(", ")));
        }
        // Safe when the arguments keep the order they were written in: moved,
        // they would be evaluated in another order.
        let kept = ordered.iter().chain(&options).zip(&named.args).all(|(a, b)| std::ptr::eq(*a, b));
        if kept {
            serde_json::json!({ "edits": [{ "span": finding.span, "text": texts.join(", ") }], "safe": true })
        } else {
            serde_json::json!({ "edits": [{ "span": finding.span, "text": texts.join(", ") }] })
        }
    });
    Some(Diagnostic { fix, ..Diagnostic::error(&finding.code, finding.message.clone(), finding.span) })
}
