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
use crate::types::narrowing::{bare_name, is_walk_projection};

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
    let many_valued = walk_values && (is_walk_projection(arg) || bare_name(arg).is_some_and(|n| env.is_many_valued_name(n)));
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

/// One member's type, read for what the folds take.
fn of_member(member: &Ty) -> Members {
    let member = unbranded(member);
    let may_be_absent = matches!(member, Ty::MaybeAbsent(_) | Ty::Absent);
    let kind = match strip_absent(&member) {
        Ty::Absent | Ty::Never => MemberKind::Nothing,
        Ty::Number => MemberKind::Of(MemberType::Number),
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
        other @ (Ty::Boolean | Ty::File | Ty::List { .. } | Ty::Tuple { .. } | Ty::Dict { .. } | Ty::Record(_) | Ty::HeldRecord(_) | Ty::MaybeAbsent(_) | Ty::Branded { .. }) => {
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
    let what = match &members.kind {
        MemberKind::Of(of) => format!("this list's members are {}", of.plural()),
        MemberKind::Other(spelled) => format!("this list's members are {spelled}"),
        // No conversion is offered: `Number.parse` and `Date.parse` refuse a
        // JSON value, which has to be given a type before any function reads it.
        MemberKind::Unknown => format!("this list's members are JSON values: each is {JSON_SHAPELESS}, so they must be given a type before a function can read them"),
        MemberKind::Untyped => "the checker does not know what this list's members are".to_string(),
        MemberKind::Nothing => return String::new(),
    };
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

/// The function that reads one value as `takes`, answering absent where it
/// does not read as one; `None` for text, which every value is written out as.
fn parse_of(takes: MemberType) -> Option<&'static str> {
    match takes {
        MemberType::Number => Some("Number.parse"),
        MemberType::Date => Some("Date.parse"),
        MemberType::Datetime => Some("DateTime.from"),
        MemberType::Text => None,
    }
}

/// The by hand conversion of each member: a member that does not read as the
/// type is then absent, which every fold skips. Text is each member written
/// out (`"${x}"`), which every value is. `None` where this release has no
/// conversion to offer.
fn remedy(each: &[Conversion], xs: &str) -> Option<String> {
    let written = |conversion: &Conversion| {
        let converted = match parse_of(conversion.takes) {
            Some(parse) => format!("map({xs}, (x) => {parse}(x))"),
            None => format!("map({xs}, (x) => \"${{x}}\")"),
        };
        conversion.call.as_ref().map_or_else(|| converted.clone(), |call| format!("{call}({converted})"))
    };
    match each {
        [only] => Some(match only.takes {
            MemberType::Text => format!("convert them first; each member is written out as text, an absent one as empty text — `{}`", written(only)),
            takes => format!("convert them first; a member that does not read as {} is skipped — `{}`", takes.one(), written(only)),
        }),
        many => {
            let each: Vec<String> = many.iter().map(|c| format!("for {} `{}`", c.takes.plural(), written(c))).collect();
            let (last, rest) = each.split_last()?;
            let named = if rest.is_empty() { last.clone() } else { format!("{} or {last}", rest.join(", ")) };
            Some(format!("convert them first; a member that does not read as one of them is skipped — {named}"))
        }
    }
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
}

/// What a typed sort's message says of a function that answers `answers`
/// for each member where it ranks by `takes`, and the remedy where one can be
/// written: the whole call by the sort that takes what it answers, and, for
/// text, the call with the key converted. `written` is `None` where the call
/// is not known as written. An empty string where it fits.
pub fn key_explained(answers: &Members, takes: MemberType, written: Option<&WrittenSort<'_>>) -> String {
    let what = match &answers.kind {
        MemberKind::Of(of) => format!("it answers {}", of.one()),
        MemberKind::Other(spelled) => format!("it answers {spelled}"),
        MemberKind::Unknown => format!("it answers a JSON value: each is {JSON_SHAPELESS}, so it must be given a type before a sort can rank by it"),
        MemberKind::Untyped => "the checker does not know what it answers".to_string(),
        MemberKind::Nothing => return String::new(),
    };
    let MemberKind::Of(of) = answers.kind else { return what };
    let Some(sibling) = movement_parser::surface::table::sibling(movement_parser::surface::table::typed_sort_of(takes).plain, of) else { return what };
    let sibling = movement_parser::surface::table::spell(sibling);
    let whole = written.and_then(|w| match w.key {
        WrittenKey::Closure { param, answers } => Some(w.call(&sibling, &format!("({param}) => {answers}"))),
        WrittenKey::Named(name) => Some(w.call(&sibling, name)),
        WrittenKey::Other => None,
    });
    let Some(whole) = whole else { return format!("{what}; `{sibling}` ranks by {}", of.plural()) };
    // Text the key answers is converted to what the sort ranks by.
    let converted = match (written, of, parse_of(takes)) {
        (Some(w @ WrittenSort { key: WrittenKey::Closure { param, answers }, .. }), MemberType::Text, Some(parse)) => {
            let sort = movement_parser::surface::table::spell(movement_parser::surface::table::typed_sort_of(takes).plain);
            Some(w.call(&sort, &format!("({param}) => {parse}({answers})")))
        }
        _ => None,
    };
    match converted {
        Some(converted) => format!("{what} — write `{whole}`, or convert the key: `{converted}`, where a member whose key does not read as {} goes last", takes.one()),
        None => format!("{what} — write `{whole}`"),
    }
}
