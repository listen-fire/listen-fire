//! What a list's members are: the one answer a function of a list of one
//! type (`Number.sum`'s member rule, families::calls) and a retired fold's
//! rewrite (`List.sum`, families::typed_spelling) both read, so the two can
//! never disagree about a list. What replaces a retired fold for each type of
//! member is the parser's table (`movement_parser::surface::table::RETIREMENTS`);
//! the remedy a message prints for members of another type is `explained`.

use movement_parser::lowering::expression::Expression;
use movement_parser::surface::table::{MemberType, OverText};

use crate::families::values::JSON_SHAPELESS;
use crate::types::field::{Ty, collection_element_of, holds_one_value, spell_type, strip_absent, unbranded};
use crate::types::infer::TypeEnv;
use crate::types::narrowing::{bare_name, direct_field_read, is_walk_projection};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberKind {
    /// No present member can be there: `[]`, an empty tuple, `[null]`.
    Nothing,
    /// Every present member is of this type.
    Of(MemberType),
    /// Known, and no one type of the table's (a boolean, a record, a list, a
    /// mixture): its type as a message spells it.
    Other(String),
    /// Typed, and anything at all: JSON (the members are, or may be, JSON
    /// values; a function cannot read one until it is given a type).
    Unknown,
    /// The checker could not type the list.
    Untyped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Members {
    pub kind: MemberKind,
    /// A member may be absent (an optional field read through a walk, a
    /// `number | null` member). Every fold skips one.
    pub may_be_absent: bool,
    /// The list is a walk read for a field (or a name bound to one): no
    /// `map` takes it, so no remedy that maps it can be written.
    pub walk_read: bool,
}

/// What `arg`'s members are, `ty` its type; `None` where it is no list (a
/// number, a text, a record). `walk_values`: a walk read for a field, or a
/// name bound to one, is the list of what every record it lands on holds,
/// as a fold's argument reads it outside walk brackets; inside them a field
/// is one record's.
pub fn members_of(env: &dyn TypeEnv, arg: &Expression, ty: Option<&Ty>, walk_values: bool) -> Option<Members> {
    let many_valued = walk_values && (is_walk_projection(arg) || bare_name(arg).is_some_and(|n| env.is_many_valued_name(n)) || records_read_through_name(env, arg).is_some());
    let of = |kind| Members { kind, may_be_absent: false, walk_read: false };
    let Some(ty) = ty else {
        // `[]` widens to nothing: no member says what its list holds.
        let empty = matches!(arg, Expression::List { elements } if elements.is_empty());
        return Some(of(if empty { MemberKind::Nothing } else { MemberKind::Untyped }));
    };
    if many_valued && holds_one_value(ty) {
        return Some(Members { walk_read: true, ..of_member(ty) });
    }
    match strip_absent(ty) {
        Ty::Tuple { of: slots, rest: None } if slots.is_empty() => Some(of(MemberKind::Nothing)),
        Ty::List { .. } | Ty::Tuple { .. } => Some(collection_element_of(ty).map_or_else(|| of(MemberKind::Untyped), |e| of_member(&e))),
        Ty::Union(_) => collection_element_of(ty).map(|e| of_member(&e)),
        Ty::Json => Some(of(MemberKind::Unknown)),
        _ => None,
    }
}

/// A field read off a name that holds a list of records (`lair.Title`, where
/// `lair = monster-[:Lair]->`): the field of each record the list holds, as
/// the walk read in place is, though it is typed as one of them. The list
/// the field is read off, where it is one.
pub fn records_read_through_name(env: &dyn TypeEnv, arg: &Expression) -> Option<Ty> {
    let (root, _) = direct_field_read(arg)?;
    let held = env.resolve_scalar(&root)?;
    let element = collection_element_of(&held)?;
    matches!(strip_absent(&element), Ty::Record(_) | Ty::HeldRecord(_)).then_some(held)
}

/// The order a walk read reached through a name comes back in: the order
/// of the records the name holds (`records_read_through_name`), or of the
/// walk read the name is bound to. `None` where `arg` is neither.
pub fn order_read_through_name(env: &dyn TypeEnv, arg: &Expression) -> Option<crate::types::field::CollectionOrder> {
    match records_read_through_name(env, arg) {
        Some(list) => Some(crate::types::field::collection_order_of(Some(&list))),
        None => env.many_valued_order(bare_name(arg)?),
    }
}

/// Whether `arg` is a list as a length reads one (`count(xs)`), `ty` its
/// type: a list or a tuple, present or not, or the empty literal `[]`
/// (which widens to no type). The one test of it: `Text.length` of such a
/// value is refused by the typed rewrite (families::typed_spelling), which
/// the call's own argument check therefore leaves alone.
pub fn is_list_value(arg: &Expression, ty: Option<&Ty>) -> bool {
    match ty.map(|ty| strip_absent(&unbranded(ty)).clone()) {
        Some(Ty::List { .. } | Ty::Tuple { .. }) => true,
        None => matches!(arg, Expression::List { elements } if elements.is_empty()),
        Some(_) => false,
    }
}

/// What one value is, as a function named for one type reads it: the
/// single value reading beside `members_of`'s, through the same member
/// classification (`member_of`), so a value and a list's members are never
/// read two ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OneValue {
    /// Of one type the table names, whether it may be absent, and for text
    /// whether it is text with a type of its own (`Kept`).
    Of { of: MemberType, may_be_absent: bool, kept: Option<Kept> },
    /// A list (`is_list_value`), and what its members are.
    List(Members),
    /// A record, a held record, or (`dict`) a dict.
    Record { dict: bool },
    /// Known, and none of these (a union of two types, a file): its type
    /// as a message spells it.
    Other(String),
    /// A JSON value, or one that may be: the opaque value rule's
    /// (MOV_JSON_OPAQUE), not converted.
    Json,
    /// Never present (`null`).
    Nothing,
    /// The checker could not type it.
    Untyped,
}

/// Text with a type of its own, which it keeps where it is read as itself
/// rather than as the text a call wrote of it: an option of a set (a
/// comparison with text outside the set is refused), or a value an owner
/// checks (where another owner's type is taken, it is refused or, as a
/// plugin's argument, warned about).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Option,
    Owned,
}

impl Kept {
    /// As a message says it is: "an option", "an owned value".
    pub fn one(self) -> &'static str {
        match self {
            Kept::Option => "an option",
            Kept::Owned => "an owned value",
        }
    }

    /// Where keeping its type refuses it, where its text was taken.
    pub fn refused(self) -> &'static str {
        match self {
            Kept::Option => "in a comparison with text outside its options",
            Kept::Owned => "where another owner's type is taken (a function's parameter, a declared write target), and warned about as a plugin's argument",
        }
    }
}

/// What `ty` keeps as text: `None` for plain text (and anything else). A
/// union keeps a type where any of its members does.
pub fn kept(ty: &Ty) -> Option<Kept> {
    match strip_absent(&unbranded(ty)) {
        Ty::Enum { .. } => Some(Kept::Option),
        Ty::Owned(_) => Some(Kept::Owned),
        Ty::Union(each) => each.iter().find_map(kept),
        _ => None,
    }
}

impl OneValue {
    /// As a message says it is: "a number", "a list", "text | number".
    pub fn described(&self) -> String {
        match self {
            OneValue::Of { of, .. } => of.one().to_string(),
            OneValue::List(_) => "a list".into(),
            OneValue::Record { dict: false } => "a record".into(),
            OneValue::Record { dict: true } => "a dict".into(),
            OneValue::Other(spelled) => spelled.clone(),
            OneValue::Json => "a JSON value".into(),
            OneValue::Nothing => "absent".into(),
            OneValue::Untyped => "a value the checker cannot type".into(),
        }
    }
}

/// What `arg` is as one value, `ty` its type.
pub fn one_value(env: &dyn TypeEnv, arg: &Expression, ty: Option<&Ty>) -> OneValue {
    if is_list_value(arg, ty) {
        return OneValue::List(members_of(env, arg, ty, false).unwrap_or(Members { kind: MemberKind::Untyped, may_be_absent: false, walk_read: false }));
    }
    let Some(ty) = ty else { return OneValue::Untyped };
    let ty = unbranded(ty);
    match strip_absent(&ty) {
        Ty::Record(_) | Ty::HeldRecord(_) => return OneValue::Record { dict: false },
        Ty::Dict { .. } => return OneValue::Record { dict: true },
        _ => {}
    }
    let one = of_member(&ty);
    match one.kind {
        MemberKind::Of(of) => OneValue::Of { of, may_be_absent: one.may_be_absent, kept: kept(&ty) },
        MemberKind::Other(spelled) => OneValue::Other(spelled),
        MemberKind::Unknown => OneValue::Json,
        MemberKind::Nothing => OneValue::Nothing,
        MemberKind::Untyped => OneValue::Untyped,
    }
}

/// What `arg` is as one value handed to a function that takes one type: its
/// `one_value`, but for two values the checker cannot type and yet knows
/// something of.
/// - A name bound to the `null` literal is the literal's value, never present.
/// - A value with no type because its own source is already refused (a name
///   nothing binds or one bound to a refused value, or `refused`: the check
///   of the value reported an error)
///   has no reading, so that fault is said once, where it is.
pub fn one_value_handed_on(env: &dyn TypeEnv, arg: &Expression, ty: Option<&Ty>, refused: bool) -> Option<OneValue> {
    if crate::types::narrowing::bare_name(arg).is_some_and(|name| env.is_null_literal(name)) {
        return Some(OneValue::Nothing);
    }
    if ty.is_none() && (refused || reads_an_unbound_name(arg, env)) {
        return None;
    }
    Some(one_value(env, arg, ty))
}

/// Whether `arg` reads a name nothing binds, or one bound to a value whose
/// own typing was refused (`SymbolTypes::refused`).
fn reads_an_unbound_name(arg: &Expression, env: &dyn TypeEnv) -> bool {
    let names = crate::slots::collect_expression_names(arg);
    names.distinct_refs().into_iter().any(|name| !names.aliases.contains(name) && (!env.name_in_scope(name) || env.is_refused_name(name)))
}

/// Whether a parameter that takes text (`File.from`'s content, `fail`'s
/// message) leaves `arg` to the typed rewrite, which refuses it with the
/// call that writes it as text: any value the checker knows that is not
/// text, short of JSON (the opaque value rule's) and of a value never
/// present. The one test of it, which the call's argument check and the
/// typed rewrite both read, so a call draws one diagnostic.
pub fn is_written_as_text(one: &OneValue) -> bool {
    match one {
        OneValue::Of { of, .. } => *of != MemberType::Text,
        OneValue::List(_) | OneValue::Record { .. } | OneValue::Other(_) => true,
        OneValue::Json | OneValue::Nothing | OneValue::Untyped => false,
    }
}

/// Whether a parameter that takes a list of text (`Text.join`'s) leaves a
/// list with these members to the typed rewrite, which maps each through
/// its own type's text: any members the checker knows that are not text,
/// and members it cannot type, short of JSON (the opaque value rule's).
pub fn members_written_as_text(members: &Members) -> bool {
    match members.kind {
        MemberKind::Of(of) => of != MemberType::Text,
        MemberKind::Other(_) | MemberKind::Untyped => true,
        MemberKind::Unknown | MemberKind::Nothing => false,
    }
}

/// A parameter for a remedy's closure (`map(xs, (x) => …)`): the first of a
/// few short names that no binding in scope holds (a closure's parameter
/// may not hide one, MOV_SHADOWED_NAME) and that `written`, the text around
/// it, never names (a parameter of a closure the remedy sits inside).
pub fn free_param(written: &str, bound: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    let named = |name: &str| written.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|word| word == name);
    ["x", "y", "z", "v", "w", "each"].into_iter().find(|name| !bound(name) && !named(name))
}

/// What a message says of one value a function named for its type cannot
/// take (the retired `Text.from` of it): what it is, and for a value the
/// checker cannot type, its text written by interpolation over `value` as
/// the author wrote it where it can be quoted. Each function named for a
/// type refuses such a value (`stdlib::Untyped::Refused`), so none is
/// printed over it.
pub fn value_explained(one: &OneValue, value: Option<&str>) -> String {
    match one {
        OneValue::Json => format!("this is a JSON value: it is {JSON_SHAPELESS}, so it must be given a type before a function can read it"),
        OneValue::Untyped => {
            let what = "the checker does not know what this value is: read it into its type first, or write";
            match value {
                Some(value) => format!("{what} `\"${{{value}}}\"`, which writes an absent value as empty text"),
                None => format!("{what} it with interpolation (`\"${{…}}\"`), which writes an absent value as empty text"),
            }
        }
        other => format!("this is {}", other.described()),
    }
}

/// One member's type, read for what the folds take.
fn of_member(member: &Ty) -> Members {
    let member = unbranded(member);
    let may_be_absent = matches!(member, Ty::MaybeAbsent(_) | Ty::Absent);
    let kind = match strip_absent(&member) {
        Ty::Absent | Ty::Never => MemberKind::Nothing,
        Ty::Number => MemberKind::Of(MemberType::Number),
        Ty::Boolean => MemberKind::Of(MemberType::Boolean),
        Ty::Text | Ty::Owned(_) | Ty::Enum { .. } => MemberKind::Of(MemberType::Text),
        Ty::Date => MemberKind::Of(MemberType::Date),
        Ty::Datetime => MemberKind::Of(MemberType::Datetime),
        Ty::Union(each) => {
            let kinds: Vec<Members> = each.iter().map(of_member).collect();
            let present: Vec<&MemberKind> = kinds.iter().map(|m| &m.kind).filter(|k| **k != MemberKind::Nothing).collect();
            let absent = may_be_absent || kinds.iter().any(|m| m.may_be_absent || m.kind == MemberKind::Nothing);
            let kind = match present.first() {
                None => MemberKind::Nothing,
                Some(first @ MemberKind::Of(_)) if present.iter().all(|k| k == first) => (*first).clone(),
                _ if present.contains(&&MemberKind::Unknown) => MemberKind::Unknown,
                _ => MemberKind::Other(spell_type(strip_absent(&member))),
            };
            return Members { kind, may_be_absent: absent, walk_read: false };
        }
        Ty::Json => MemberKind::Unknown,
        other @ (Ty::File | Ty::List { .. } | Ty::Tuple { .. } | Ty::Dict { .. } | Ty::Record(_) | Ty::HeldRecord(_) | Ty::MaybeAbsent(_) | Ty::Branded { .. }) => {
            MemberKind::Other(spell_type(other))
        }
    };
    Members { kind, may_be_absent, walk_read: false }
}

impl Members {
    /// The members fit a function that takes a list of `takes`: an absent
    /// member is skipped, and a list with none is the empty list's answer.
    pub fn fit(&self, takes: MemberType) -> bool {
        match self.kind {
            MemberKind::Nothing => true,
            MemberKind::Of(of) => of == takes,
            MemberKind::Other(_) | MemberKind::Unknown | MemberKind::Untyped => false,
        }
    }
}

/// What a function that takes a list of `takes` is called, for a remedy to
/// hand the converted list to; `None` where the remedy is the converted list
/// alone (a member rule's own message).
pub struct Conversion {
    pub takes: MemberType,
    pub call: Option<String>,
    /// The function ranks the members (a sort): one that does not read as
    /// its type goes last, where a fold skips it.
    pub ranks: bool,
    /// The arguments after the list, as `call` takes them (a sort's
    /// settings, `{ order: "desc" }`).
    pub then: Option<String>,
    /// The conversion's closure parameter (`free_param`).
    pub param: &'static str,
}

impl Conversion {
    /// To `takes`, handed to `call` (a function's spelling, which says
    /// whether it ranks the members).
    pub fn to(takes: MemberType, call: Option<String>) -> Self {
        Conversion { takes, ranks: false, call, then: None, param: "x" }.ranked_if(None)
    }

    /// Ranked where `function` (or the call) is a typed sort.
    pub fn ranked_if(mut self, function: Option<&str>) -> Self {
        self.ranks = function.or(self.call.as_deref()).is_some_and(movement_parser::surface::table::is_typed_sort);
        self
    }
}

/// What a message says of members that do not fit, and the remedy where one
/// can be written: the one place each remedy's text is built. `each` is what
/// the members may be converted to: one function, or (a retired fold with a
/// successor per type) one per type, each with its own remedy. `xs` is the
/// list as the author wrote it, or `None` where no remedy can be written
/// (inside walk brackets no closure is; nor where the written text is
/// unknown). `over_text`: what a list of text is given: converted to the type
/// (`OverText::Converted`), or sorted for its first (`OverText::Ordered`, the
/// smallest or largest of text).
pub fn explained(members: &Members, each: &[Conversion], xs: Option<&str>, over_text: OverText) -> String {
    let Some(what) = said(members) else { return String::new() };
    // Text has no smallest or largest of its own: it is sorted, which a walk
    // read is too (no `map` is written).
    if let (MemberKind::Of(MemberType::Text), OverText::Ordered { descending }, Some(xs)) = (&members.kind, over_text, xs) {
        let sort = movement_parser::surface::table::spell(movement_parser::surface::table::typed_sort_of(MemberType::Text).plain);
        let sorted = if descending { format!("{sort}({xs}, {{ order: \"desc\" }})") } else { format!("{sort}({xs})") };
        return format!("{what}: sort them and take the first — `first({sorted})`");
    }
    let converts = match members.kind {
        MemberKind::Of(MemberType::Text) => over_text == OverText::Converted,
        MemberKind::Untyped => true,
        _ => false,
    };
    let xs = xs.filter(|_| !members.walk_read);
    match xs.filter(|_| converts).and_then(|xs| remedy(each, xs)) {
        Some(remedy) => format!("{what}: {remedy}"),
        None => what,
    }
}

/// What a message says the members are; `None` where none can be there.
fn said(members: &Members) -> Option<String> {
    Some(match &members.kind {
        MemberKind::Of(of) => format!("this list's members are {}", of.plural()),
        MemberKind::Other(spelled) => format!("this list's members are {spelled}"),
        // No conversion is offered: `Number.parse` and `Date.parse` refuse a
        // JSON value, which has to be given a type before any function reads it.
        MemberKind::Unknown => format!("this list's members are JSON values: each is {JSON_SHAPELESS}, so they must be given a type before a function can read them"),
        MemberKind::Untyped => "the checker does not know what this list's members are".to_string(),
        MemberKind::Nothing => return None,
    })
}

/// What a message says of members that interpolation writes out as they
/// are (`"${x}"`: members the checker cannot type, or of several plain
/// types), and the remedy that writes each so and hands the list to
/// `conversion`'s call: `None` where no remedy can be written (`xs` unknown,
/// or a walk read, which no `map` takes). The caller decides the members
/// are each written out so (`typed_spelling::ValueKind::Joined`).
pub fn each_written_out(members: &Members, conversion: &Conversion, xs: Option<&str>) -> Option<String> {
    let what = said(members)?;
    let xs = xs.filter(|_| !members.walk_read)?;
    Some(format!("{what}: {}", remedy(std::slice::from_ref(conversion), xs)?))
}

/// The function that reads one value as `takes`, answering absent where it
/// does not read as one; `None` for text, which every value is written out as.
pub fn parse_of(takes: MemberType) -> Option<&'static str> {
    match takes {
        MemberType::Number => Some("Number.parse"),
        MemberType::Date => Some("Date.parse"),
        MemberType::Datetime => Some("DateTime.parse"),
        // No function reads a value as a boolean, and no list of one type
        // takes booleans: no conversion is offered.
        MemberType::Text | MemberType::Boolean => None,
    }
}

/// The by hand conversion of each member: a member that does not read as the
/// type is then absent, which every fold skips. Text is each member written
/// out (`"${x}"`), which every value is. `None` where this release has no
/// conversion to offer.
fn remedy(each: &[Conversion], xs: &str) -> Option<String> {
    let written = |conversion: &Conversion| {
        let x = conversion.param;
        let converted = match parse_of(conversion.takes) {
            Some(parse) => format!("map({xs}, ({x}) => {parse}({x}))"),
            None => format!("map({xs}, ({x}) => \"${{{x}}}\")"),
        };
        let then = conversion.then.as_ref().map(|then| format!(", {then}")).unwrap_or_default();
        conversion.call.as_ref().map_or_else(|| converted.clone(), |call| format!("{call}({converted}{then})"))
    };
    let fate = |c: &Conversion| if c.ranks { "goes last" } else { "is skipped" };
    match each {
        [only] => Some(match only.takes {
            MemberType::Text => format!("convert them first; {} — `{}`", written_as_text("member", only.ranks), written(only)),
            takes => format!("convert them first; a member that does not read as {} {} — `{}`", takes.one(), fate(only), written(only)),
        }),
        many => {
            let each: Vec<String> = many.iter().map(|c| format!("for {} `{}`", c.takes.plural(), written(c))).collect();
            let (last, rest) = each.split_last()?;
            let named = if rest.is_empty() { last.clone() } else { format!("{} or {last}", rest.join(", ")) };
            Some(format!("convert them first; a member that does not read as one of them {} — {named}", fate(&many[0])))
        }
    }
}

/// What writing a value out as text (`"${x}"`) makes of it, for a remedy
/// that converts each `what` (a member, a key) to text: the engine writes a
/// record as `[object Object]` and a list as its members joined by commas.
/// `ranks`: the text is then sorted, where empty text goes first.
fn written_as_text(what: &str, ranks: bool) -> String {
    let sorted = if ranks { ", which sorts first" } else { "" };
    format!("this writes text, numbers, booleans and dates as their text, and an absent {what} as empty text{sorted}; it is not for records or lists")
}

/// What one value is, read as a list's member is: what a typed sort's
/// function answers for each member (`Number.sort(xs, (x) => x.Score)`),
/// which the sort holds to its type as the member rule holds a list.
pub fn member_of(ty: &Ty) -> Members {
    of_member(ty)
}

/// A typed sort by a function key, as the author wrote it: the pieces its
/// remedies rewrite the whole call from.
pub struct WrittenSort<'w> {
    pub list: &'w str,
    pub key: WrittenKey<'w>,
    /// The settings record, as written (`{ order: "desc" }`).
    pub settings: Option<&'w str>,
}

pub enum WrittenKey<'w> {
    /// `(r) => r.Name`: one untyped parameter, one expression answered.
    Closure { param: &'w str, answers: &'w str },
    /// A function named (`score`).
    Named(&'w str),
    /// Anything else (a body of statements, a typed parameter): no call is
    /// rewritten from it.
    Other,
}

impl WrittenSort<'_> {
    /// The call `sort` (`Text.sort`) with this list, the key `key` and these
    /// settings.
    fn call(&self, sort: &str, key: &str) -> String {
        match self.settings {
            Some(settings) => format!("{sort}({}, {key}, {settings})", self.list),
            None => format!("{sort}({}, {key})", self.list),
        }
    }

    /// The call by `sort`, its key as written: `None` where the key is not
    /// written as one call can be rewritten from.
    pub fn by(&self, sort: &str) -> Option<String> {
        match self.key {
            WrittenKey::Closure { param, answers } => Some(self.call(sort, &format!("({param}) => {answers}"))),
            WrittenKey::Named(name) => Some(self.call(sort, name)),
            WrittenKey::Other => None,
        }
    }

    /// The call by the sort of `takes`, its key converted to what that sort
    /// ranks by (`Number.sort(rows, (r) => Number.parse(r.x))`): `None`
    /// where the key is not written as one call can rewrite.
    fn converted(&self, takes: MemberType) -> Option<String> {
        let (param, answers) = match self.key {
            WrittenKey::Closure { param, answers } => (param.to_string(), answers.to_string()),
            // A parameter the function's own name cannot be.
            WrittenKey::Named(name) => {
                let param = ["r", "x"].into_iter().find(|p| *p != name)?;
                (param.to_string(), format!("{name}({param})"))
            }
            WrittenKey::Other => return None,
        };
        let key = match parse_of(takes) {
            Some(parse) => format!("({param}) => {parse}({answers})"),
            // Text written inside quotes cannot hold quotes of its own.
            None if !answers.contains('"') => format!("({param}) => \"${{{answers}}}\""),
            None => return None,
        };
        let sort = movement_parser::surface::table::spell(movement_parser::surface::table::typed_sort_of(takes).plain);
        Some(self.call(&sort, &key))
    }
}

/// What converting a sort's key to `takes` does to it, said before the
/// converted call.
fn key_conversion(takes: MemberType) -> String {
    match takes {
        MemberType::Text => written_as_text("key", true),
        takes => format!("a member whose key does not read as {} goes last", takes.one()),
    }
}

/// Whether a typed sort ranking by `takes` can rank by a key that answers
/// `answers`: one of its type, or one that may be absent (which goes last).
/// A key that never answers a value has nothing to rank by.
pub fn key_fits(answers: &Members, takes: MemberType) -> bool {
    answers.kind != MemberKind::Nothing && answers.fit(takes)
}

/// What a typed sort's message says of a function that answers `answers`
/// for each member where it ranks by `takes` (and does not fit, `key_fits`),
/// and the remedy where one can be written: the whole call by the sort that
/// takes what it answers, and, for text or a key the checker cannot type, the
/// call with the key converted. `written` is `None` where the call is not
/// known as written. Where it is one of several sorts (the retired `sort`'s
/// successors), a key the checker cannot type is converted for each.
pub fn key_explained(answers: &Members, takes: &[MemberType], written: Option<&WrittenSort<'_>>) -> String {
    let what = match &answers.kind {
        MemberKind::Of(of) => format!("it answers {}", of.one()),
        MemberKind::Other(spelled) => format!("it answers {spelled}"),
        MemberKind::Unknown => format!("it answers a JSON value: each is {JSON_SHAPELESS}, so it must be given a type before a sort can rank by it"),
        MemberKind::Untyped => {
            let what = "the checker does not know what it answers";
            return match (takes, written) {
                ([one], written) => match written.and_then(|w| w.converted(*one)) {
                    Some(converted) => format!("{what}: convert the key first; {} — `{converted}`", key_conversion(*one)),
                    None => format!("{what}: convert it to {} first", one.one()),
                },
                (many, Some(written)) => {
                    let each: Option<Vec<String>> = many.iter().map(|t| written.converted(*t).map(|c| format!("for {} `{c}`", t.plural()))).collect();
                    match each.as_deref().and_then(|each| each.split_last()) {
                        Some((last, rest)) => {
                            let named = if rest.is_empty() { last.clone() } else { format!("{} or {last}", rest.join(", ")) };
                            format!("{what}: convert the key first; a member whose key does not read as the type goes last — {named}")
                        }
                        None => format!("{what}: convert it first"),
                    }
                }
                (_, None) => format!("{what}: convert it first"),
            };
        }
        MemberKind::Nothing => return "it never answers a value, so there is nothing to rank the members by".to_string(),
    };
    let (MemberKind::Of(of), [takes]) = (&answers.kind, takes) else { return what };
    let (of, takes) = (*of, *takes);
    let Some(sibling) = movement_parser::surface::table::sibling(movement_parser::surface::table::typed_sort_of(takes).plain, of) else { return what };
    let sibling = movement_parser::surface::table::spell(sibling);
    let whole = written.and_then(|w| w.by(&sibling));
    let Some(whole) = whole else { return format!("{what}; `{sibling}` ranks by {}", of.plural()) };
    // Text the key answers is converted to what the sort ranks by.
    let converted = written.filter(|_| of == MemberType::Text && parse_of(takes).is_some()).and_then(|w| w.converted(takes));
    match converted {
        Some(converted) => format!("{what} — write `{whole}`, or convert the key: `{converted}`, where {}", key_conversion(takes)),
        None => format!("{what} — write `{whole}`"),
    }
}
