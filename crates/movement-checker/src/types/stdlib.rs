//! The standard library's signatures (checker/standard_library.ts and the
//! function families of expression/stdlib.ts): each built-in's parameters,
//! what it returns, its one-line summary and what it does beyond answering. Generated from
//! `standardLibrary()` on 2026-10-15; a function added there is added here.
//! The summaries are the language's own: the handbook's language search
//! reads this table (`standard_library_json`, through the engine's wasm),
//! not the TypeScript registry.

use super::field::{Ty, maybe_absent};

/// `BuiltinParamType`: what a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    Scalar,
    Text,
    Number,
    /// One boolean (`Boolean.toText`).
    Boolean,
    /// One date.
    Date,
    /// One date and time (`DateTime.toDate`).
    Datetime,
    File,
    /// A list of plain values, each read as a value (`List.distinct` compares
    /// them with `==`).
    List,
    /// A list of anything, records included, whose members the function only
    /// moves, cuts, counts or pairs and never reads (`List.take`), as
    /// TypeScript types `take<T>(xs: T[], n: number): T[]`.
    AnyList,
    /// A list whose members are lists or pairs (`List.transpose`, `List.keyFind`):
    /// its members may differ in type from one place to the next, as a pair
    /// of a text and a number does, so it is not read as one value.
    Nested,
    /// A list whose members are numbers (`Number.sum`).
    Numbers,
    /// A list whose members are dates (`Date.earliest`).
    Dates,
    /// A list whose members are date and times (`DateTime.earliest`).
    Datetimes,
    /// A list whose members are text (`Text.sort`).
    Texts,
    Any,
    Record,
    /// A dict: what `List.groupBy` or `List.keyBy` answers, or a `{ … }` literal.
    Dict,
    Options,
    Function,
    Type,
    Shape,
}

impl ParamType {
    /// `BuiltinParamType`'s spelling (`numberList`).
    pub fn spelling(self) -> &'static str {
        match self {
            ParamType::Scalar => "scalar",
            ParamType::Text => "text",
            ParamType::Number => "number",
            ParamType::Boolean => "boolean",
            ParamType::Date => "date",
            ParamType::Datetime => "datetime",
            ParamType::File => "file",
            ParamType::List => "list",
            ParamType::AnyList => "anyList",
            ParamType::Nested => "nestedList",
            ParamType::Numbers => "numberList",
            ParamType::Dates => "dateList",
            ParamType::Datetimes => "datetimeList",
            ParamType::Texts => "textList",
            ParamType::Any => "any",
            ParamType::Record => "record",
            ParamType::Dict => "dict",
            ParamType::Options => "options",
            ParamType::Function => "function",
            ParamType::Type => "type",
            ParamType::Shape => "shape",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arity {
    One,
    Optional,
    Rest,
}

#[derive(Debug, Clone, Copy)]
pub struct Param {
    /// As the signature names it (`describeBuiltin`).
    pub name: &'static str,
    pub ty: ParamType,
    pub arity: Arity,
    /// What handed here is the typed rewrite's to refuse, with the call
    /// that takes it: the argument check says nothing of it, so the call
    /// draws one diagnostic.
    pub respelled: Respelled,
    /// What it does with a value the checker cannot type.
    pub untyped: Untyped,
}

/// What a parameter does with a value the checker cannot type
/// (`members::OneValue::Untyped`). A function that takes one type refuses
/// it, with the call that reads it first (`typed_spelling::not_taken`);
/// a parse function is where such a value is read into a type, so it takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untyped {
    Taken,
    Refused,
}

impl Param {
    /// The same parameter, refusing a value the checker cannot type.
    const fn known(self) -> Param {
        Param { untyped: Untyped::Refused, ..self }
    }
}

/// What a list written into text was joined by (a part of an interpolated
/// text or a `Text.concat` argument, one tree), as a remedy's `Text.join`
/// takes it: a comma, no space (movement-engine embed::text_part_list).
pub const LIST_IN_TEXT_JOINED_BY: &str = "\",\"";

/// What a parameter leaves to the typed rewrite (families::typed_spelling).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Respelled {
    No,
    /// A list (`Text.length(xs)` is `count(xs)`: `members::is_list_value`).
    List,
    /// Any value that is not text (`members::is_written_as_text`): the
    /// rewrite writes it as text first (`fail(Number.toText(n))`), a list
    /// joined by `joined_by` as the call's remedy prints it.
    NotText { joined_by: &'static str },
    /// Each part of a text (`Text.concat`'s, which lowers to the tree
    /// interpolation does): as `NotText`, short of what the text rule
    /// refuses in any part (`values::refused_in_text`). A module can be
    /// handed the old call inside walk brackets, where it builds the text.
    TextPart { joined_by: &'static str },
    /// A list whose members are not text (`Text.join`'s): the rewrite maps
    /// each through its own type's text first
    /// (`map(xs, (x) => Number.toText(x))`), short of what the join rule
    /// refuses in a member.
    TextMembers,
    /// A value of another type than the function reads, where the row of
    /// what it reads a value as (`Builtin::converts_to`,
    /// `table::as_type`) says what that value is: the rewrite names it
    /// (`Number.parse(n)` is `n`).
    Converted,
    /// The one value of a retired call that reads one (`Date.from`): the
    /// rewrite says what is true of any value it knows the type of.
    Retired,
    /// One date, or one date and time (the parameter's type), given text or
    /// the other of the two: the function's row of what it writes for a value
    /// of that type (`table::takes_row`) names the rewrite, which wraps the
    /// argument (`Date.addDays(Date.parse(t), 7)`) or renames the callee
    /// (`DateTime.format(t, p)`).
    Takes,
}

/// What a built-in returns: a fixed type, or one derived from its arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Returns {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    File,
    ListOfText,
    ListOfNumber,
    MaybeAbsentText,
    /// Two texts, or absent (`Text.splitOnce`'s: what comes before and after).
    MaybeAbsentTextPair,
    /// Pairs of texts, or absent (`Url.parseQuery`'s: each key with its value).
    MaybeAbsentTextPairs,
    /// A URL's seven parts, or absent (`Url.parse`'s).
    MaybeAbsentUrlParts,
    MaybeAbsentNumber,
    MaybeAbsentDate,
    MaybeAbsentDatetime,
    /// Never returns: the run fails there (`fail("…")`).
    Never,
    Derived,
}

impl Returns {
    /// The type as a program writes it, or `derived`.
    pub fn describe(self) -> String {
        self.ty().map_or_else(|| "derived".to_string(), |ty| super::field::spell_type(&ty))
    }

    pub fn ty(self) -> Option<Ty> {
        Some(match self {
            Returns::Text => Ty::Text,
            Returns::Number => Ty::Number,
            Returns::Boolean => Ty::Boolean,
            Returns::Date => Ty::Date,
            Returns::Datetime => Ty::Datetime,
            Returns::File => Ty::File,
            Returns::ListOfText => Ty::list(Ty::Text),
            Returns::ListOfNumber => Ty::list(Ty::Number),
            Returns::MaybeAbsentText => maybe_absent(Ty::Text),
            Returns::MaybeAbsentTextPair => maybe_absent(text_pair()),
            Returns::MaybeAbsentTextPairs => maybe_absent(Ty::list(text_pair())),
            Returns::MaybeAbsentUrlParts => maybe_absent(url_parts()),
            Returns::MaybeAbsentNumber => maybe_absent(Ty::Number),
            Returns::MaybeAbsentDate => maybe_absent(Ty::Date),
            Returns::MaybeAbsentDatetime => maybe_absent(Ty::Datetime),
            Returns::Never => Ty::Never,
            Returns::Derived => return None,
        })
    }
}

fn text_pair() -> Ty {
    Ty::Tuple { of: std::rc::Rc::new(vec![Some(Ty::Text), Some(Ty::Text)]), rest: None }
}

/// What `Url.parse` answers: Gleam's `Uri` as a dict of its seven parts, each
/// absent where the URL has none and the path always text.
fn url_parts() -> Ty {
    let part = |ty: Ty| Some(maybe_absent(ty));
    let shape: movement_parser::catalog::types::JsMap<Option<Ty>> = movement_parser::catalog::types::JsMap(
        [
            ("scheme", part(Ty::Text)),
            ("userinfo", part(Ty::Text)),
            ("host", part(Ty::Text)),
            ("port", part(Ty::Number)),
            ("path", Some(Ty::Text)),
            ("query", part(Ty::Text)),
            ("fragment", part(Ty::Text)),
        ]
        .into_iter()
        .map(|(key, ty)| (key.to_string(), ty))
        .collect(),
    );
    Ty::Dict { of: std::rc::Rc::new(Ty::Json), shape: Some(std::rc::Rc::new(shape)) }
}

#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    /// As the author writes it (`DATE.PARSE`).
    pub name: &'static str,
    pub params: &'static [Param],
    pub returns: Returns,
    /// One line for listings: what calling it gives back. `RETIRED — …` for a
    /// built-in kept only so old automations still read.
    pub summary: &'static str,
    /// A function of a namespaced family (`stdlibFunctionById` finds it).
    pub family: bool,
    /// What calling it does beyond answering: the function around the call does it too.
    pub effects: Effects,
    /// The parameter whose value it answers written as text
    /// (`DateTime.toIso`'s): where that value's own type is wanted, the value
    /// itself is the remedy (families::value_itself).
    pub text_of: Option<usize>,
    /// What it reads its one value as (`Number.parse` a number): given a
    /// value of a type it does not take, the row of that type
    /// (`table::as_type`) says what the value is (`Respelled::Converted`).
    pub converts_to: Option<movement_parser::surface::table::MemberType>,
}

/// A built-in's declared effects (`DeclaredEffectRow`): the sources it reads,
/// by the name a row lists them under, whether it calls a model, whether
/// it reads the run's pinned instant, and whether it draws from the run's
/// seed: what only a run can answer, as a clock read is.
#[derive(Debug, Clone, Copy)]
pub struct Effects {
    pub reads: &'static [&'static str],
    pub ai: bool,
    pub now: bool,
    pub random: bool,
}

const PURE: Effects = Effects { reads: &[], ai: false, now: false, random: false };
const AI_ROW: Effects = Effects { ai: true, ..PURE };
const CLOCK: Effects = Effects { now: true, ..PURE };
const RANDOM: Effects = Effects { random: true, ..PURE };
const fn reads(sources: &'static [&'static str]) -> Effects {
    Effects { reads: sources, ..PURE }
}

impl Builtin {
    /// `builtinParamAt`: the parameter an argument at `index` binds to.
    pub fn param_at(&self, index: usize) -> Option<&Param> {
        self.params.get(index).or_else(|| self.params.last().filter(|p| p.arity == Arity::Rest))
    }

    /// `describeBuiltin`: the signature as the author reads it (`SPLIT(text, separator?)`).
    pub fn describe(&self) -> String {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|param| match param.arity {
                Arity::One => param.name.to_string(),
                Arity::Optional => format!("{}?", param.name),
                Arity::Rest => format!("…{}", param.name),
            })
            .collect();
        format!("{}({})", self.name, params.join(", "))
    }
}

const fn p(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, arity: Arity::One, respelled: Respelled::No, untyped: Untyped::Taken }
}
const fn opt(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, arity: Arity::Optional, respelled: Respelled::No, untyped: Untyped::Taken }
}
const fn rest(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, arity: Arity::Rest, respelled: Respelled::No, untyped: Untyped::Taken }
}
/// Text whose list is respelled (`Respelled::List`).
const fn text_not_list(name: &'static str) -> Param {
    Param { name, ty: ParamType::Text, arity: Arity::One, respelled: Respelled::List, untyped: Untyped::Taken }
}
/// A value read as one type, another type's value respelled
/// (`Respelled::Converted`).
const fn converted(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, arity: Arity::One, respelled: Respelled::Converted, untyped: Untyped::Taken }
}
/// A date or a date and time, any other written as one
/// (`Respelled::Takes`), and one the checker cannot type refused.
const fn taking(name: &'static str, ty: ParamType) -> Param {
    Param { name, ty, arity: Arity::One, respelled: Respelled::Takes, untyped: Untyped::Refused }
}
/// Text, any other value respelled as text (`Respelled::NotText`), and one
/// the checker cannot type refused.
const fn text_only(name: &'static str, joined_by: &'static str) -> Param {
    Param { name, ty: ParamType::Text, arity: Arity::One, respelled: Respelled::NotText { joined_by }, untyped: Untyped::Refused }
}

use ParamType as T;
use Returns as R;

macro_rules! b {
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal) => {
        b!($name, [$($param),*], $returns, $summary, effects: PURE)
    };
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal, family) => {
        b!($name, [$($param),*], $returns, $summary, family, effects: PURE)
    };
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal, effects: $effects:expr) => {
        Builtin { name: $name, params: &[$($param),*], returns: $returns, summary: $summary, family: false, effects: $effects, text_of: None, converts_to: None }
    };
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal, family, effects: $effects:expr) => {
        Builtin { name: $name, params: &[$($param),*], returns: $returns, summary: $summary, family: true, effects: $effects, text_of: None, converts_to: None }
    };
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal, family, text_of: $at:expr) => {
        Builtin { name: $name, params: &[$($param),*], returns: $returns, summary: $summary, family: true, effects: PURE, text_of: Some($at), converts_to: None }
    };
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal, converts_to: $to:ident) => {
        Builtin { name: $name, params: &[$($param),*], returns: $returns, summary: $summary, family: false, effects: PURE, text_of: None, converts_to: Some(movement_parser::surface::table::MemberType::$to) }
    };
    ($name:literal, [$($param:expr),*], $returns:expr, $summary:literal, family, converts_to: $to:ident) => {
        Builtin { name: $name, params: &[$($param),*], returns: $returns, summary: $summary, family: true, effects: PURE, text_of: None, converts_to: Some(movement_parser::surface::table::MemberType::$to) }
    };
}

pub static STANDARD_LIBRARY: &[Builtin] = &[
    b!("ISNULL", [p("value", T::Any)], R::Boolean, "whether a value is absent"),
    b!("COALESCE", [rest("values", T::Any)], R::Derived, "the first argument that is present"),
    b!("TRIM", [p("text", T::Text)], R::Text, "text without its leading and trailing whitespace"),
    b!("LOWER", [p("text", T::Text)], R::Text, "text in lower case"),
    b!("UPPER", [p("text", T::Text)], R::Text, "text in upper case"),
    b!("LENGTH", [text_not_list("text")], R::Number, "a text's characters, counted"),
    b!("ABS", [p("number", T::Number)], R::Number, "a number without its sign"),
    b!("ROUND", [p("number", T::Number)], R::Number, "a number rounded to a whole one"),
    b!("FLOOR", [p("number", T::Number)], R::Number, "a number rounded down"),
    b!("CEIL", [p("number", T::Number)], R::Number, "a number rounded up"),
    // Retired: every value the checker knows is the typed rewrite's, which
    // writes it as its type's own text (`table::as_text`).
    b!("TOSTRING", [Param { respelled: Respelled::NotText { joined_by: ", " }, ..p("value", T::Scalar) }], R::Text, "RETIRED — a value written as text (a number is NUMBER.TO_TEXT's, a boolean BOOLEAN.TO_TEXT's)"),
    b!("TONUMBER", [converted("value", T::Text)], R::Number, "RETIRED — text read as a number (Number.parse)", converts_to: Number),
    b!("MULTI", [rest("values", T::Any)], R::Derived, "the present arguments as one list, lists flattened one level"),
    b!("SPLIT", [p("text", T::Text), opt("separator", T::Text)], R::ListOfText, "text cut into its trimmed, non-empty parts"),
    // Retired: what a value is as a date, or a date and time, is the typed
    // rewrite's (`table::as_type`).
    b!("DATE", [Param { respelled: Respelled::Retired, ..p("value", T::Scalar) }], R::Date, "RETIRED — a value read as a date (a date and time is DATETIME.TO_DATE's, text DATETIME.TO_DATE of DATETIME.PARSE's)"),
    b!("DATETIME", [Param { respelled: Respelled::Retired, ..p("value", T::Scalar) }], R::Datetime, "RETIRED — a value read as a date and time (text is DATETIME.PARSE's, a date DATETIME.AT's)"),
    b!("NUMBER", [converted("text", T::Text)], R::Number, "the number a text holds — of \" 12 \" it is 12; text that holds no number is absent", converts_to: Number),
    b!("FIRST", [p("collection", T::Any)], R::Derived, "the first member, absent when there is none"),
    b!("LAST", [p("collection", T::Any)], R::Derived, "the last member, absent when there is none"),
    b!("ONLY", [p("collection", T::Any)], R::Derived, "the one member, absent when there is none; more than one fails the run"),
    b!("COUNT", [p("collection", T::Any)], R::Number, "how many members"),
    b!("SUM", [p("collection", T::Any)], R::Number, "RETIRED — the members added up (a list of numbers is NUMBER.SUM's)"),
    b!("AVG", [p("collection", T::Any)], R::Number, "RETIRED — the members averaged (a list of numbers is NUMBER.AVERAGE's)"),
    b!("MIN", [p("collection", T::Any)], R::Derived, "RETIRED — the smallest member (of a list of numbers, NUMBER.SMALLEST)"),
    b!("MAX", [p("collection", T::Any)], R::Derived, "RETIRED — the largest member (of a list of numbers, NUMBER.LARGEST)"),
    b!("JOIN", [Param { respelled: Respelled::TextMembers, ..p("list", T::Texts) }, opt("separator", T::Text)], R::Text, "the members joined into text"),
    b!("COLLECT", [p("collection", T::Any)], R::Derived, "the members as a list"),
    b!("LLM_AGG", [p("collection", T::Any), opt("instruction", T::Text)], R::Derived, "the members summarised by a model", effects: AI_ROW),
    b!("AI", [p("prompt", T::Text), opt("tier", T::Text)], R::Derived, "RETIRED — removed in 0.17: a model's answer to the prompt's text alone; a value drawn from data is read off extractOne", effects: AI_ROW),
    b!("CONCAT", [Param { respelled: Respelled::TextPart { joined_by: LIST_IN_TEXT_JOINED_BY }, ..rest("parts", T::Text).known() }], R::Text, "the arguments joined into one text"),
    b!("KG_EXISTS", [p("query", T::Text), rest("params", T::Any)], R::Boolean, "RETIRED — whether a knowledge-graph query finds anything", effects: reads(&["the knowledge graph"])),
    b!("KG_VALUE", [p("query", T::Text), rest("params", T::Any)], R::Derived, "RETIRED — a value a knowledge-graph query reads", effects: reads(&["the knowledge graph"])),
    b!("EXTRACT_VALUE", [rest("values", T::Any)], R::Derived, "RETIRED — a scalar extracted by a model", effects: AI_ROW),
    b!("AT", [p("collection", T::Any), p("index", T::Any)], R::Derived, "a list's member by position, or a dict's by key"),
    b!("SORT", [p("collection", T::Any), opt("key", T::Any), opt("direction", T::Any)], R::Derived, "the members in order"),
    b!("FILE", [text_only("content", "\"\\n\""), p("type", T::Text)], R::File, "content rendered as a file — FILE(content, \"pdf\" | \"text\")"),
    b!("READ", [p("file", T::File)], R::Text, "a file's text", effects: reads(&["files"])),
    b!("CHUNKS", [p("text", T::Text), p("options", T::Options)], R::Derived, "text cut into pieces — CHUNKS(text, { size | entities, overlap })"),
    b!("EXISTS", [p("walk", T::Any)], R::Boolean, "whether a walk lands anywhere"),
    b!("MAP", [p("collection", T::List), opt("settings", T::Options), p("function", T::Function)], R::Derived, "each member through a function"),
    b!("FILTER", [p("collection", T::List), opt("settings", T::Options), p("function", T::Function)], R::Derived, "the members a function keeps"),
    b!("REDUCE", [p("collection", T::List), opt("start", T::Any), p("function", T::Function)], R::Derived, "the members folded into one value; with no start the first member starts, and [] is absent"),
    b!("GROUPBY", [p("collection", T::List), p("key", T::Function)], R::Derived, "the members grouped by a key"),
    b!("KEYBY", [p("collection", T::List), p("key", T::Function)], R::Derived, "the members by a unique key"),
    b!("INDEXMAP", [p("list", T::List), opt("settings", T::Options), p("function", T::Function)], R::Derived, "each member and its position through a function — List.indexMap([\"a\", \"b\"], (x, i) => i) is [0, 1]; the position counts from 0"),
    b!("INDEXFOLD", [p("list", T::List), p("start", T::Any), p("function", T::Function)], R::Derived, "the members folded into one value, the function handed each member's position — List.indexFold(xs, (carried, x, i) => …, start); the position counts from 0, and [] is the start"),
    b!("MAP2", [p("list", T::List), p("other", T::List), opt("settings", T::Options), p("function", T::Function)], R::Derived, "the members of two lists through a function, pair by pair — List.map2([1, 2], [3], (x, y) => x + y) is [4]; it stops at the shorter list"),
    b!("MAPFOLD", [p("list", T::List), p("start", T::Any), p("function", T::Function)], R::Derived, "a value carried through a list while each member is mapped — List.mapFold([1, 2], (carried, x) => [carried + x, carried], 0) is [3, [0, 1]]; [] is [start, []]"),
    b!("REDUCERIGHT", [p("list", T::List), p("start", T::Any), p("function", T::Function)], R::Derived, "the members folded into one value from the last — List.reduceRight(xs, (carried, x) => …, start); [] is the start"),
    b!("FOLDUNTIL", [p("list", T::List), p("start", T::Any), p("function", T::Function)], R::Derived, "the members folded until the function answers { value, done: true } — List.foldUntil(xs, (carried, x) => { value, done }, start) answers that value; [] is the start"),
    b!("SCAN", [p("list", T::List), p("start", T::Any), p("function", T::Function)], R::Derived, "every value a fold carries, in order — List.scan([1, 2], (carried, x) => carried + x, 0) is [1, 3]; the start is not in the answer, and [] is []"),
    b!("TAKEWHILE", [p("list", T::List), p("test", T::Function)], R::Derived, "the first members while a test passes — List.takeWhile([5, 3, 2], (x) => x > 2) is [5, 3]; it tests no member after the first that fails"),
    b!("DROPWHILE", [p("list", T::List), p("test", T::Function)], R::Derived, "the members from the first a test fails — List.dropWhile([5, 3, 2], (x) => x > 4) is [3, 2]; it tests no member after that one"),
    b!("SPLITWHILE", [p("list", T::List), p("test", T::Function)], R::Derived, "a list cut at the first member a test fails — List.splitWhile([5, 3, 2], (x) => x > 4) is [[5], [3, 2]]"),
    b!("CHUNK", [p("list", T::List), p("key", T::Function)], R::Derived, "runs of members whose keys are == — List.chunk([1, 1, 2], (x) => x % 2) is [[1, 1], [2]]; [] is []"),
    b!("FLATMAP", [p("list", T::List), opt("settings", T::Options), p("function", T::Function)], R::Derived, "each member through a function that answers a list, the lists joined — List.flatMap([1, 2], (x) => [x, x]) is [1, 1, 2, 2]; one level"),
    b!("RANGE", [p("from", T::Number), p("to", T::Number), p("start", T::Any), p("function", T::Function)], R::Derived, "a fold over the whole numbers from one number up to, not including, another — Number.range(0, 3, (carried, n) => carried + n, 0) is 3; it counts down when from is larger, and equal ends run nothing"),
    b!("MEMBERS", [p("type", T::Type)], R::Derived, "a closed type's values, in declaration order"),
    b!("EXTRACT", [p("content", T::Any), p("shape", T::Shape), opt("settings", T::Options)], R::Derived, "the records a model finds in content, of a declared shape", effects: AI_ROW),
    b!("EXTRACTONE", [p("content", T::Any), p("shape", T::Shape), opt("settings", T::Options)], R::Derived, "the single record content describes, of a declared shape, or absent", effects: AI_ROW),
    b!("CURRENCY.GET_NUMBER_FROM_FIGURE", [p("figure", T::Text)], R::MaybeAbsentNumber, "the numeric amount in a money figure — CURRENCY.GET_NUMBER_FROM_FIGURE(\"£1.2m\") is 1200000; text with no figure is absent", family),
    b!("CURRENCY.GET_CODE_FROM_FIGURE", [p("figure", T::Text)], R::MaybeAbsentText, "the ISO currency code in a money figure — CURRENCY.GET_CODE_FROM_FIGURE(\"£1.2m\") is \"GBP\"; text naming no currency is absent", family),
    b!("CURRENCY.FORMAT_FIGURE", [p("number", T::Number), p("code", T::Text)], R::MaybeAbsentText, "a number as a money figure — the inverse of GET_NUMBER_FROM_FIGURE — CURRENCY.FORMAT_FIGURE(1200000, \"EUR\") is \"€1.2M\"; a code with no symbol prints after the amount (\"1.2M CHF\"); an empty or unknown code prints the bare number", family),
    b!("DATE.PARSE", [converted("text", T::Text)], R::MaybeAbsentDate, "a written date as an ISO date — DATE.PARSE(\"12 March 2026\") is \"2026-03-12\"; unreadable text is absent", family, converts_to: Date),
    b!("DATE.ADD_DAYS", [taking("date", T::Date), p("days", T::Number)], R::Date, "a date shifted by whole days — DATE.ADD_DAYS(DATE.PARSE(\"2026-03-12\"), 7) is \"2026-03-19\"", family),
    b!("DATE.DAYS_BETWEEN", [taking("from", T::Date), taking("to", T::Date)], R::Number, "the whole calendar days from one date to another — DATE.DAYS_BETWEEN(DATE.PARSE(\"2026-03-12\"), DATE.PARSE(\"2026-03-26\")) is 14, and negative when `to` is the earlier; absent when either is absent", family),
    b!("DATE.FORMAT", [taking("value", T::Date), p("pattern", T::Text)], R::Text, "a date written out — DATE.FORMAT(DATE.PARSE(\"2026-08-31\"), \"MMMM D, YYYY\") is \"August 31, 2026\". Tokens: YYYY YY MMMM MMM MM M DD D dddd ddd HH H mm m ss s; anything else is printed as written", family),
    b!("DATE.FORMAT_ISO", [taking("value", T::Datetime)], R::Text, "a date and time written as a full ISO 8601 UTC timestamp", family, text_of: 0),
    b!("DATE.TODAY", [p("zone", T::Text)], R::Date, "the calendar date it is right now in a place — DATE.TODAY(\"Europe/Berlin\") is \"2026-03-12\" from 00:00 to 23:59 there. The zone is written down (an IANA name like \"Europe/Berlin\", \"America/New_York\", \"UTC\")", family, effects: CLOCK),
    b!("DATE.EARLIEST", [p("list", T::Dates)], R::MaybeAbsentDate, "the earliest of a list of dates, as it was held; an absent member is skipped, and an empty list is absent", family),
    b!("DATE.LATEST", [p("list", T::Dates)], R::MaybeAbsentDate, "the latest of a list of dates, as it was held; an absent member is skipped, and an empty list is absent", family),
    b!("DATETIME.AT", [taking("date", T::Date), p("time", T::Text), p("zone", T::Text)], R::Datetime, "the instant a wall-clock time on a date names in a place — DATETIME.AT(DATE.PARSE(\"2026-06-15\"), \"07:00\", \"Europe/Berlin\") is 05:00 UTC. Move days with DATE.ADD_DAYS on the date and anchor each end separately, and a daylight-saving change takes care of itself", family),
    b!("DATETIME.EARLIEST", [p("list", T::Datetimes)], R::MaybeAbsentDatetime, "the earliest of a list of date and times, as it was held; an absent member is skipped, and an empty list is absent", family),
    b!("DATETIME.LATEST", [p("list", T::Datetimes)], R::MaybeAbsentDatetime, "the latest of a list of date and times, as it was held; an absent member is skipped, and an empty list is absent", family),
    b!("DATE.SORT", [p("list", T::Dates), opt("order", T::Text)], R::Derived, "a list of dates in order, earliest first, or latest first with { order: \"desc\" }; an absent member, or one that reads as no date, goes last. By a function key, the members in the order of the dates it answers", family),
    b!("DATETIME.SORT", [p("list", T::Datetimes), opt("order", T::Text)], R::Derived, "a list of date and times in order, earliest first, or latest first with { order: \"desc\" }; an absent member, or one that reads as no date and time, goes last. By a function key, the members in the order of the date and times it answers", family),
    b!("TEXT.REGEX_EXTRACT", [p("text", T::Text), p("pattern", T::Text), opt("group", T::Number)], R::MaybeAbsentText, "the first regex match (the first capture group when the pattern has one) — absent when nothing matches", family),
    b!("TEXT.SLUG", [p("text", T::Text)], R::Text, "a lowercase-hyphen slug — TEXT.SLUG(\"Acme Corp Ltd.\") is \"acme-corp-ltd\"", family),
    b!("TEXT.PAIRS", [p("record", T::Record), opt("separator", T::Text)], R::Text, "a record or dict rendered as key=value pairs, keys in written order, joined by `separator` (default \" | \") — TEXT.PAIRS({ name: \"Acme\", url: \"acme.com\" }) is \"name=Acme | url=acme.com\"; a nested node/edge field is skipped, not stringified", family),
    b!("TEXT.SORT", [p("list", T::Texts), opt("order", T::Text)], R::Derived, "a list of text in order, by code point with no locale (\"Zoe\" before \"adam\", \"10\" before \"9\"), or the other way with { order: \"desc\" }; an absent member goes last. By a function key, the members in the order of the text it answers", family),
    b!("TEXT.SERIALISE", [p("value", T::Any), p("format", T::Text)], R::Text, "any value written out as text for a prompt, the same bytes every time it is the same value — TEXT.SERIALISE(deal, \"JSON\") is the record's fields as indented JSON with keys sorted, its nested nodes under their edge names as lists; an absent value is null, a file is its name/type/size and never its contents. The format is written down; \"JSON\" is the only one so far", family),
    b!("TEXT.STARTS_WITH", [p("text", T::Text), p("prefix", T::Text)], R::Boolean, "whether a text starts with another, character by character — TEXT.STARTS_WITH(\"Re: Hi\", \"Re:\") is true; an empty prefix is true", family),
    b!("TEXT.ENDS_WITH", [p("text", T::Text), p("suffix", T::Text)], R::Boolean, "whether a text ends with another, character by character — TEXT.ENDS_WITH(\"report.pdf\", \".pdf\") is true; an empty suffix is true", family),
    b!("TEXT.REPLACE_ALL", [p("text", T::Text), p("each", T::Text), p("with", T::Text)], R::Text, "a text with every match of each replaced, as written — TEXT.REPLACE_ALL(\"a-b-c\", \"-\", \"+\") is \"a+b+c\"; `$&` in with is text, and an empty each replaces nothing", family),
    b!("TEXT.TRIM_START", [p("text", T::Text)], R::Text, "a text without its leading whitespace", family),
    b!("TEXT.TRIM_END", [p("text", T::Text)], R::Text, "a text without its trailing whitespace", family),
    b!("TEXT.REMOVE_PREFIX", [p("text", T::Text), p("prefix", T::Text)], R::Text, "a text without a prefix — TEXT.REMOVE_PREFIX(\"Re: Hi\", \"Re: \") is \"Hi\"; unchanged when it does not start so", family),
    b!("TEXT.REMOVE_SUFFIX", [p("text", T::Text), p("suffix", T::Text)], R::Text, "a text without a suffix — TEXT.REMOVE_SUFFIX(\"report.pdf\", \".pdf\") is \"report\"; unchanged when it does not end so", family),
    b!("TEXT.CROP", [p("text", T::Text), p("before", T::Text)], R::Text, "a text from the first match of before on — TEXT.CROP(\"The Lone Gunmen\", \"Lone\") is \"Lone Gunmen\"; no match is the whole text", family),
    b!("TEXT.SPLIT_ONCE", [p("text", T::Text), p("on", T::Text)], R::MaybeAbsentTextPair, "a text cut at the first match of on, nothing trimmed — TEXT.SPLIT_ONCE(\"a=b=c\", \"=\") is [\"a\", \"b=c\"]; absent when there is no match", family),
    b!("TEXT.REPEAT", [p("text", T::Text), p("times", T::Number)], R::Text, "a text repeated — TEXT.REPEAT(\"ab\", 3) is \"ababab\"; 0 or fewer times is empty. A run that would build a text past the limit of one text's size fails before it builds", family),
    b!("TEXT.CAPITALISE", [p("text", T::Text)], R::Text, "a text with its first character in upper case and the rest in lower case — TEXT.CAPITALISE(\"hELLO\") is \"Hello\"", family),
    b!("TEXT.FIRST", [p("text", T::Text)], R::MaybeAbsentText, "a text's first character, as a person sees it — TEXT.FIRST(\"Hi\") is \"H\"; absent for empty text", family),
    b!("TEXT.LAST", [p("text", T::Text)], R::MaybeAbsentText, "a text's last character, as a person sees it — TEXT.LAST(\"Hi\") is \"i\"; absent for empty text", family),
    b!("TEXT.SLICE", [p("text", T::Text), p("start", T::Number), opt("end", T::Number)], R::Text, "the characters of a text from start up to, not including, end — TEXT.SLICE(\"Hello\", 1, -1) is \"ell\"; a negative place counts from the end, no end is to the end, and a start at or past the end is empty", family),
    b!("TEXT.DROP_START", [p("text", T::Text), p("count", T::Number)], R::Text, "a text without its first characters — TEXT.DROP_START(\"Hello\", 2) is \"llo\"; 0 or below is the whole text, and past its length is empty", family),
    b!("TEXT.DROP_END", [p("text", T::Text), p("count", T::Number)], R::Text, "a text without its last characters — TEXT.DROP_END(\"Hello\", 2) is \"Hel\"; 0 or below is the whole text, and past its length is empty", family),
    b!("TEXT.PAD_START", [p("text", T::Text), p("length", T::Number), p("pad", T::Text)], R::Text, "a text padded at its start to a length in characters — TEXT.PAD_START(\"7\", 3, \"0\") is \"007\"; the pad repeats and is cut to fit, and a text that long already, or an empty pad, is unchanged", family),
    b!("TEXT.PAD_END", [p("text", T::Text), p("length", T::Number), p("pad", T::Text)], R::Text, "a text padded at its end to a length in characters — TEXT.PAD_END(\"7\", 3, \"0\") is \"700\"; the pad repeats and is cut to fit, and a text that long already, or an empty pad, is unchanged", family),
    b!("TEXT.REVERSE", [p("text", T::Text)], R::Text, "a text's characters turned around, an accent kept on its letter — TEXT.REVERSE(\"abc\") is \"cba\"", family),
    b!("TEXT.POP_GRAPHEME", [p("text", T::Text)], R::MaybeAbsentTextPair, "a text's first character and the rest — TEXT.POP_GRAPHEME(\"Hi\") is [\"H\", \"i\"]; absent for empty text", family),
    b!("TEXT.TO_GRAPHEMES", [p("text", T::Text)], R::ListOfText, "a text's characters, as a person sees them — TEXT.TO_GRAPHEMES(\"Hi\") is [\"H\", \"i\"]; empty text is []", family),
    b!("TEXT.TO_CODE_POINTS", [p("text", T::Text)], R::ListOfNumber, "a text's Unicode code points — TEXT.TO_CODE_POINTS(\"Hi\") is [72, 105]; empty text is []", family),
    b!("TEXT.FROM_CODE_POINT", [p("numbers", T::Numbers)], R::MaybeAbsentText, "the text a list of Unicode code points makes — TEXT.FROM_CODE_POINT([72, 105]) is \"Hi\"; absent if any member is no Unicode scalar value", family),
    b!("URL.HOST", [p("text", T::Text)], R::MaybeAbsentText, "the host of a URL or a scheme-less address, lowercased and otherwise verbatim (`www.` kept, no port, no path) — URL.HOST(\"https://WWW.Acme.com:8080/x\") is \"www.acme.com\", URL.HOST(\"acme.com:8080\") is \"acme.com\"; an email (`joe@acme.com`) is not a host, and text that names no address at all is absent", family),
    b!("URL.PARSE", [p("text", T::Text)], R::MaybeAbsentUrlParts, "a URL read by RFC 3986 into its parts { scheme, userinfo, host, port, path, query, fragment }, each absent where the URL has none and the path always text — URL.PARSE(\"https://acme.com:8080/a?b=c#d\") is { scheme: \"https\", userinfo: null, host: \"acme.com\", port: 8080, path: \"/a\", query: \"b=c\", fragment: \"d\" }; text that is no URL is absent", family),
    b!("URL.TO_TEXT", [p("parts", T::Dict)], R::Text, "a URL's parts, as URL.PARSE answers them, written as text, a part left out where it is absent — URL.TO_TEXT({ scheme: \"http\", host: \"acme.com\", path: \"/a\", query: \"b=c\" }) is \"http://acme.com/a?b=c\"", family),
    b!("URL.ORIGIN", [p("text", T::Text)], R::MaybeAbsentText, "the scheme, host and port of an http or https URL, lowercased, without the scheme's default port — URL.ORIGIN(\"https://acme.com:443/a\") is \"https://acme.com\"; absent for any other scheme or for a URL with no host", family),
    b!("URL.MERGE", [p("base", T::Text), p("relative", T::Text)], R::MaybeAbsentText, "a relative URL resolved against an absolute base, as RFC 3986 says — URL.MERGE(\"http://acme.com/a/b\", \"../c\") is \"http://acme.com/c\"; absent when the base has no scheme and host, or either is no URL", family),
    b!("URL.PATH_SEGMENTS", [p("path", T::Text)], R::ListOfText, "the segments of a URL's path, `.` and `..` resolved and empty segments dropped, each kept as written — URL.PATH_SEGMENTS(\"/a/./b/../c//d\") is [\"a\", \"c\", \"d\"]", family),
    b!("URL.PARSE_QUERY", [p("query", T::Text)], R::MaybeAbsentTextPairs, "a query's keys and values, each percent decoded and a `+` read as a space, as a list of [key, value] pairs — URL.PARSE_QUERY(\"a=1&b=x%20y\") is [[\"a\", \"1\"], [\"b\", \"x y\"]]; a key with no `=` has the value \"\"; absent for a broken percent escape", family),
    b!("URL.QUERY_TO_TEXT", [p("pairs", T::Nested)], R::Text, "a list of [key, value] pairs written as a query, each percent encoded — URL.QUERY_TO_TEXT([[\"a\", \"1\"], [\"b\", \"x y\"]]) is \"a=1&b=x%20y\"; [] is the empty text", family),
    b!("URL.PERCENT_ENCODE", [p("text", T::Text)], R::Text, "a text with every character but letters, digits and `-._~` written as percent escapes of its UTF-8 bytes — URL.PERCENT_ENCODE(\"100% great\") is \"100%25%20great\"", family),
    b!("URL.PERCENT_DECODE", [p("text", T::Text)], R::MaybeAbsentText, "a text with its percent escapes read as UTF-8 bytes, a `+` left as it is — URL.PERCENT_DECODE(\"100%25%20great+fun\") is \"100% great+fun\"; absent for a broken escape or for bytes that are no text", family),
    b!("LIST.DISTINCT", [p("list", T::List)], R::Derived, "a list of plain values with repeats removed (equal as `==` compares them), each kept where it first appears — an ordered list stays in order, one in no order stays in none", family),
    b!("LIST.TAKE", [p("list", T::AnyList), p("count", T::Number)], R::Derived, "the first members of a list — LIST.TAKE([1, 2, 3], 2) is [1, 2]; a count of 0 or below is [], and one past the list is the whole list. A list in no order has no first members", family),
    b!("LIST.DROP", [p("list", T::AnyList), p("count", T::Number)], R::Derived, "a list without its first members — LIST.DROP([1, 2, 3], 2) is [3]; a count of 0 or below is the whole list, and one past the list is []. A list in no order has no first members", family),
    b!("LIST.REST", [p("list", T::AnyList)], R::Derived, "a list without its first member — LIST.REST([1, 2, 3]) is [2, 3]; absent for []. A list in no order has no first member", family),
    b!("LIST.REVERSE", [p("list", T::AnyList)], R::Derived, "a list turned around — LIST.REVERSE([1, 2, 3]) is [3, 2, 1]. A list in no order has no order to turn", family),
    b!("LIST.SPLIT", [p("list", T::AnyList), p("at", T::Number)], R::Derived, "a list cut in two after its first members — LIST.SPLIT([1, 2, 3], 1) is [[1], [2, 3]]; 0 or below is [[], list], and past the list is [list, []]. A list in no order has no first members", family),
    b!("LIST.ZIP", [p("a", T::AnyList), p("b", T::AnyList)], R::Derived, "two lists paired member by member — LIST.ZIP([1, 2, 3], [\"a\", \"b\"]) is [[1, \"a\"], [2, \"b\"]]; it stops at the shorter list. A list in no order has no pairs", family),
    b!("LIST.STRICT_ZIP", [p("a", T::AnyList), p("b", T::AnyList)], R::Derived, "two lists paired member by member, or absent when their lengths differ — LIST.STRICT_ZIP([1, 2], [\"a\", \"b\"]) is [[1, \"a\"], [2, \"b\"]]", family),
    b!("LIST.UNZIP", [p("pairs", T::Nested)], R::Derived, "a list of pairs taken apart into the list of their first members and the list of their second — LIST.UNZIP([[1, \"a\"], [2, \"b\"]]) is [[1, 2], [\"a\", \"b\"]]; [] is [[], []]", family),
    b!("LIST.TRANSPOSE", [p("lists", T::Nested)], R::Derived, "the rows of a list of lists turned into its columns — LIST.TRANSPOSE([[1, 2, 3], [4, 5, 6]]) is [[1, 4], [2, 5], [3, 6]]; a shorter row adds what it has", family),
    b!("LIST.INTERLEAVE", [p("lists", T::Nested)], R::Derived, "one member from each list in turn — LIST.INTERLEAVE([[1, 2], [10, 20]]) is [1, 10, 2, 20]; a list that has run out is skipped", family),
    b!("LIST.INTERSPERSE", [p("list", T::AnyList), p("between", T::Any)], R::Derived, "a value put between the members of a list — LIST.INTERSPERSE([1, 2, 3], 0) is [1, 0, 2, 0, 3]; [] and one member are unchanged", family),
    b!("LIST.WINDOW", [p("list", T::AnyList), p("size", T::Number)], R::Derived, "every run of a size of neighbouring members — LIST.WINDOW([1, 2, 3, 4], 2) is [[1, 2], [2, 3], [3, 4]]; a size past the list is []; a size below 1 fails the run", family),
    b!("LIST.WINDOW_BY2", [p("list", T::AnyList)], R::Derived, "each member paired with the next — LIST.WINDOW_BY2([1, 2, 3]) is [[1, 2], [2, 3]]; fewer than 2 members is []", family),
    b!("LIST.SIZED_CHUNK", [p("list", T::AnyList), p("size", T::Number)], R::Derived, "a list cut into pieces of a size — LIST.SIZED_CHUNK([1, 2, 3, 4, 5], 2) is [[1, 2], [3, 4], [5]]; the last piece may be shorter; a size below 1 fails the run", family),
    b!("LIST.REPEAT", [p("value", T::Any), p("times", T::Number)], R::Derived, "a list of one value repeated — LIST.REPEAT(\"a\", 3) is [\"a\", \"a\", \"a\"]; 0 or fewer times is []. A run that would build more than the limit of one list's members fails before it builds", family),
    b!("LIST.COMBINATIONS", [p("list", T::AnyList), p("size", T::Number)], R::Derived, "every way to choose a size of members, in the list's order — LIST.COMBINATIONS([1, 2, 3], 2) is [[1, 2], [1, 3], [2, 3]]; a size of 0 is [[]], and one past the list is []. A run that would build more than the limit of one list's members fails before it builds", family),
    b!("LIST.COMBINATION_PAIRS", [p("list", T::AnyList)], R::Derived, "every pair of two members, in the list's order — LIST.COMBINATION_PAIRS([1, 2, 3]) is [[1, 2], [1, 3], [2, 3]]; fewer than 2 members is []", family),
    b!("LIST.PERMUTATIONS", [p("list", T::AnyList)], R::Derived, "every order the members can come in — LIST.PERMUTATIONS([1, 2, 3]) is [[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]]; [] is [[]]. A run that would build more than the limit of one list's members fails before it builds", family),
    b!("LIST.FLAT", [p("lists", T::Nested)], R::Derived, "a list of lists joined into one list, one level — LIST.FLAT([[1, 2], [3]]) is [1, 2, 3]; an absent member is skipped", family),
    b!("LIST.KEY_FIND", [p("pairs", T::Nested), p("key", T::Any)], R::Derived, "the value of the first pair whose key equals a key — LIST.KEY_FIND([[\"a\", 1], [\"b\", 2]], \"b\") is 2; absent when no pair has it", family),
    b!("LIST.KEY_FILTER", [p("pairs", T::Nested), p("key", T::Any)], R::Derived, "the values of every pair whose key equals a key — LIST.KEY_FILTER([[\"a\", 1], [\"b\", 2], [\"a\", 3]], \"a\") is [1, 3]; none is []", family),
    b!("LIST.KEY_POP", [p("pairs", T::Nested), p("key", T::Any)], R::Derived, "the value of the first pair whose key equals a key, with the pairs left — LIST.KEY_POP([[\"a\", 1], [\"b\", 2]], \"a\") is [1, [[\"b\", 2]]]; absent when no pair has it", family),
    b!("LIST.KEY_SET", [p("pairs", T::Nested), p("key", T::Any), p("value", T::Any)], R::Derived, "the pairs with a key's value set — LIST.KEY_SET([[\"a\", 1]], \"a\", 9) is [[\"a\", 9]]; the first pair with the key changes, and a key no pair has is added at the end", family),
    b!("LIST.SHUFFLE", [p("list", T::AnyList)], R::Derived, "the same members in an order chosen at random, from the run's seed — LIST.SHUFFLE([1, 2, 3]) may be [3, 1, 2]; [] is []", family, effects: RANDOM),
    b!("LIST.SAMPLE", [p("list", T::AnyList), p("count", T::Number)], R::Derived, "up to a count of members chosen at random, in no order, from the run's seed — LIST.SAMPLE([1, 2, 3], 2) may be [3, 1]; a count past the list is the whole list, and 0 or below is []", family, effects: RANDOM),
    b!("DICT.KEYS", [p("dict", T::Dict)], R::Derived, "a dict's keys, as a list of text in no order — each key once; sort them before taking the first, joining or folding", family),
    b!("DICT.VALUES", [p("dict", T::Dict)], R::Derived, "a dict's values, as a list in no order — a dict of groups answers its groups", family),
    b!("DICT.ENTRIES", [p("dict", T::Dict)], R::Derived, "a dict's entries, each a `{ key, value }` dict, as a list in no order — sort them by their key before taking the first, joining or folding", family),
    b!("NUMBER.SUM", [p("list", T::Numbers)], R::Number, "a list of numbers added up — NUMBER.SUM([3, 1, 2]) is 6; an empty list is 0", family),
    b!("NUMBER.AVERAGE", [p("list", T::Numbers)], R::MaybeAbsentNumber, "the mean of a list of numbers — NUMBER.AVERAGE([1, 2]) is 1.5; an empty list is absent", family),
    b!("NUMBER.SMALLEST", [p("list", T::Numbers)], R::MaybeAbsentNumber, "the smallest of a list of numbers — NUMBER.SMALLEST([3, 1, 2]) is 1; an empty list is absent", family),
    b!("NUMBER.LARGEST", [p("list", T::Numbers)], R::MaybeAbsentNumber, "the largest of a list of numbers — NUMBER.LARGEST([3, 1, 2]) is 3; an empty list is absent", family),
    b!("NUMBER.TO_PRECISION", [p("number", T::Number), p("places", T::Number)], R::Number, "a number rounded to a number of decimal places — NUMBER.TO_PRECISION(2.345, 2) is 2.35; a negative number of places rounds to tens, hundreds and so on", family),
    b!("NUMBER.SORT", [p("list", T::Numbers), opt("order", T::Text)], R::Derived, "a list of numbers in order, smallest first, or largest first with { order: \"desc\" }; an absent member goes last. By a function key, the members in the order of the numbers it answers", family),
    b!("NUMBER.TO_TEXT", [p("number", T::Number).known()], R::Text, "a number written as text, in its shortest digits — NUMBER.TO_TEXT(1.5) is \"1.5\", NUMBER.TO_TEXT(1e21) is \"1e+21\"; what interpolation writes", family),
    b!("NUMBER.POW", [p("base", T::Number), p("exponent", T::Number)], R::MaybeAbsentNumber, "a number raised to a power — NUMBER.POW(2, 10) is 1024; absent for a negative base with a fractional exponent, 0 to a negative exponent, or an answer past the largest number", family),
    b!("NUMBER.MAX", [p("a", T::Number), p("b", T::Number)], R::Number, "the larger of two numbers — NUMBER.MAX(3, 7) is 7; the largest of a list is NUMBER.LARGEST's", family),
    b!("NUMBER.MIN", [p("a", T::Number), p("b", T::Number)], R::Number, "the smaller of two numbers — NUMBER.MIN(3, 7) is 3; the smallest of a list is NUMBER.SMALLEST's", family),
    b!("NUMBER.MODULO", [p("a", T::Number), p("b", T::Number)], R::MaybeAbsentNumber, "the remainder of a divided by b, with the sign of b — NUMBER.MODULO(-3, 2) is 1, where -3 % 2 is -1; absent for a b of 0", family),
    b!("NUMBER.TRUNC", [p("x", T::Number)], R::Number, "a number with its fraction dropped, towards 0 — NUMBER.TRUNC(-1.5) is -1", family),
    b!("NUMBER.SQRT", [p("x", T::Number)], R::MaybeAbsentNumber, "a number's square root — NUMBER.SQRT(16) is 4; absent below 0", family),
    b!("NUMBER.EXP", [p("x", T::Number)], R::MaybeAbsentNumber, "e raised to a number — NUMBER.EXP(1) is 2.718281828459045; absent past the largest number", family),
    b!("NUMBER.LOG", [p("x", T::Number)], R::MaybeAbsentNumber, "a number's natural logarithm — NUMBER.LOG(1) is 0; absent for 0 or below", family),
    b!("NUMBER.PRODUCT", [p("list", T::Numbers)], R::Number, "a list of numbers multiplied together — NUMBER.PRODUCT([2, 3, 5]) is 30; an empty list is 1, and an absent member is skipped", family),
    b!("NUMBER.LOOSELY_EQUALS", [p("a", T::Number), p("b", T::Number), p("tolerance", T::Number)], R::Boolean, "whether two numbers differ by at most a tolerance — NUMBER.LOOSELY_EQUALS(1, 1.05, 0.1) is true; a negative tolerance is never met", family),
    b!("NUMBER.TO_BASE_TEXT", [p("n", T::Number), p("base", T::Number)], R::MaybeAbsentText, "a whole number written in a base from 2 to 36, in upper case digits — NUMBER.TO_BASE_TEXT(255, 16) is \"FF\", NUMBER.TO_BASE_TEXT(-10, 2) is \"-1010\"; absent for another base, a fraction, or a number past 2^53 - 1", family),
    b!("NUMBER.BASE_PARSE", [p("text", T::Text), p("base", T::Number)], R::MaybeAbsentNumber, "the whole number a text writes in a base from 2 to 36, in either letter case, with a leading - read — NUMBER.BASE_PARSE(\"ff\", 16) is 255; absent for another base, text that is no number in that base, or a number past 2^53 - 1", family),
    b!("NUMBER.BITWISE_AND", [p("a", T::Number), p("b", T::Number)], R::MaybeAbsentNumber, "the bits two whole numbers share, as two's complement — NUMBER.BITWISE_AND(12, 10) is 8; absent for a fraction or a number past 2^53 - 1", family),
    b!("NUMBER.BITWISE_OR", [p("a", T::Number), p("b", T::Number)], R::MaybeAbsentNumber, "the bits either of two whole numbers has — NUMBER.BITWISE_OR(12, 10) is 14; absent for a fraction or a number past 2^53 - 1", family),
    b!("NUMBER.BITWISE_EXCLUSIVE_OR", [p("a", T::Number), p("b", T::Number)], R::MaybeAbsentNumber, "the bits only one of two whole numbers has — NUMBER.BITWISE_EXCLUSIVE_OR(12, 10) is 6; absent for a fraction or a number past 2^53 - 1", family),
    b!("NUMBER.BITWISE_NOT", [p("n", T::Number)], R::MaybeAbsentNumber, "a whole number with every bit flipped — NUMBER.BITWISE_NOT(5) is -6; absent for a fraction or a number past 2^53 - 1", family),
    b!("NUMBER.BITWISE_SHIFT_LEFT", [p("n", T::Number), p("by", T::Number)], R::MaybeAbsentNumber, "a whole number's bits moved left — NUMBER.BITWISE_SHIFT_LEFT(1, 4) is 16; absent when the answer passes 2^53 - 1", family),
    b!("NUMBER.BITWISE_SHIFT_RIGHT", [p("n", T::Number), p("by", T::Number)], R::MaybeAbsentNumber, "a whole number's bits moved right, keeping its sign — NUMBER.BITWISE_SHIFT_RIGHT(-16, 2) is -4", family),
    b!("NUMBER.RANDOM", [p("max", T::Number)], R::Number, "a whole number chosen at random from 0 up to, not including, max, as NUMBER.FLOOR of a fraction times max — NUMBER.RANDOM(6) is one of 0 to 5, from the run's seed; 0 is 0, a negative max is from max up to 0, and NUMBER.RANDOM(2.5) is 0, 1 or 2. Not for secrets or anything an attacker must not guess", family, effects: RANDOM),
    b!("BOOLEAN.TO_TEXT", [p("boolean", T::Boolean).known()], R::Text, "a boolean written as text — \"true\" or \"false\"", family),
    b!("DATETIME.PARSE", [converted("text", T::Text)], R::MaybeAbsentDatetime, "a written date and time read as an instant, in UTC with milliseconds — DATETIME.PARSE(\"2026-03-12T10:00:00+01:00\") is \"2026-03-12T09:00:00.000Z\"; a date alone is midnight UTC, text with no offset is UTC, and unreadable text is absent", family, converts_to: Datetime),
    b!("DATETIME.TO_DATE", [converted("datetime", T::Datetime).known()], R::Date, "a date and time's calendar date in UTC — DATETIME.TO_DATE of \"2026-03-12T23:30:00-05:00\" is \"2026-03-13\"", family, converts_to: Date),
    b!("DATETIME.FORMAT", [p("datetime", T::Datetime).known(), p("pattern", T::Text)], R::Text, "a date and time written out from its UTC fields — the tokens of DATE.FORMAT; anything else is printed as written", family),
    b!("NUMBER.FORMAT", [p("number", T::Number), p("style", T::Text)], R::MaybeAbsentText, "a number written out — \"compact\" abbreviates with K/M/B/T (NUMBER.FORMAT(1200000, \"compact\") is \"1.2M\"); \"grouped\" adds thousands separators (NUMBER.FORMAT(1200000, \"grouped\") is \"1,200,000\")", family),
];

/// `fail("…")` inside an expression: its canonical call is `ERROR(…)`, the
/// statement's word — no member of the library (`builtin_under`).
pub static FAIL: Builtin = b!("ERROR", [text_only("message", "\", \"")], R::Never, "fails the run with the message; never returns");

/// The built-in a call in a value names: the library's, or `fail`'s, whose
/// message is held to its parameter as any argument is.
pub fn value_builtin(name: &str) -> Option<&'static Builtin> {
    if name.eq_ignore_ascii_case(FAIL.name) {
        return Some(&FAIL);
    }
    lookup_builtin(name)
}

/// `sort(xs, f, settings)` by a function key: the tree calls it
/// `SORTBY(xs, settings, f)` (movement_parser::surface::table::SORT_BY), a
/// collection op like `GROUPBY`.
pub static SORT_BY: Builtin = b!("SORTBY", [p("collection", T::List), opt("settings", T::Options), p("key", T::Function)], R::Derived, "the members in the order of what a function answers for each");

/// A typed sort by a function key (`Number.sort(xs, f)`): the tree calls it
/// `SORTBY_NUMBER(xs, settings, f)` and the rest
/// (movement_parser::surface::table::TYPED_SORTS), as `SORT_BY`.
pub static TYPED_SORTS_BY: [Builtin; 4] = [
    b!("SORTBY_NUMBER", [p("collection", T::List), opt("settings", T::Options), p("key", T::Function)], R::Derived, "the members in the order of the numbers a function answers for each"),
    b!("SORTBY_TEXT", [p("collection", T::List), opt("settings", T::Options), p("key", T::Function)], R::Derived, "the members in the order of the text a function answers for each"),
    b!("SORTBY_DATE", [p("collection", T::List), opt("settings", T::Options), p("key", T::Function)], R::Derived, "the members in the order of the dates a function answers for each"),
    b!("SORTBY_DATETIME", [p("collection", T::List), opt("settings", T::Options), p("key", T::Function)], R::Derived, "the members in the order of the date and times a function answers for each"),
];

/// The built-in `name` calls: the library's, the `fail` of an expression and
/// `sort` (or a typed sort) by a function key.
pub fn builtin_under(name: &str) -> Option<&'static Builtin> {
    if name == FAIL.name {
        return Some(&FAIL);
    }
    if name == SORT_BY.name {
        return Some(&SORT_BY);
    }
    if let Some(keyed) = TYPED_SORTS_BY.iter().find(|b| b.name == name) {
        return Some(keyed);
    }
    lookup_builtin(name)
}

/// The library as JSON, in table order: `[{name, params: [{name, type,
/// optional?, rest?}], returns, summary}]`, `returns` a type as
/// a program writes it or `derived`. What the engine's wasm
/// `standard_library` export answers.
pub fn standard_library_json() -> serde_json::Value {
    let entry = |b: &Builtin| {
        let params: Vec<serde_json::Value> = b
            .params
            .iter()
            .map(|param| {
                let mut out = serde_json::json!({ "name": param.name, "type": param.ty.spelling() });
                match param.arity {
                    Arity::One => {}
                    Arity::Optional => out["optional"] = true.into(),
                    Arity::Rest => out["rest"] = true.into(),
                }
                out
            })
            .collect();
        serde_json::json!({ "name": b.name, "params": params, "returns": b.returns.describe(), "summary": b.summary })
    };
    STANDARD_LIBRARY.iter().map(entry).collect()
}

/// `lookupBuiltin`: by name, in any letter case.
pub fn lookup_builtin(name: &str) -> Option<&'static Builtin> {
    STANDARD_LIBRARY.iter().find(|b| b.name.eq_ignore_ascii_case(name))
}

/// `stdlibFunctionById`: a namespaced family's function, by its lowercased id.
pub fn stdlib_function_by_id(id: &str) -> Option<&'static Builtin> {
    lookup_builtin(id).filter(|b| b.family)
}

/// `readsAsValue`: whether a parameter reads its argument as a value.
impl ParamType {
    /// The one type of the one value it takes, as the table names it.
    pub fn one(self) -> Option<movement_parser::surface::table::MemberType> {
        use movement_parser::surface::table::MemberType;
        match self {
            T::Text => Some(MemberType::Text),
            T::Number => Some(MemberType::Number),
            T::Boolean => Some(MemberType::Boolean),
            T::Date => Some(MemberType::Date),
            T::Datetime => Some(MemberType::Datetime),
            _ => None,
        }
    }

    /// The one type each member of the list it takes must be (the member
    /// rule, families::members), where it takes a list of one type.
    pub fn members(self) -> Option<movement_parser::surface::table::MemberType> {
        match self {
            T::Numbers => Some(movement_parser::surface::table::MemberType::Number),
            T::Dates => Some(movement_parser::surface::table::MemberType::Date),
            T::Datetimes => Some(movement_parser::surface::table::MemberType::Datetime),
            T::Texts => Some(movement_parser::surface::table::MemberType::Text),
            T::Scalar | T::Text | T::Number | T::Boolean | T::Date | T::Datetime | T::File | T::List | T::AnyList | T::Nested | T::Any | T::Record | T::Dict | T::Options | T::Function | T::Type | T::Shape => None,
        }
    }
}

pub fn reads_as_value(param: ParamType) -> bool {
    matches!(param, T::Scalar | T::Text | T::Number | T::Boolean | T::Date | T::Datetime | T::File | T::List | T::Numbers | T::Dates | T::Datetimes | T::Texts)
}

/// `paramAccepts`: whether a value of `ty` is one `param` takes.
pub fn param_accepts(param: ParamType, ty: &Ty) -> bool {
    match ty {
        Ty::MaybeAbsent(of) => param_accepts(param, of),
        Ty::Absent | Ty::Never => true,
        Ty::Union(members) => members.iter().all(|m| param_accepts(param, m)),
        Ty::Branded { of, .. } => param_accepts(param, of),
        Ty::Text | Ty::Owned(_) | Ty::Enum { .. } => matches!(param, T::Scalar | T::Text),
        Ty::Number => matches!(param, T::Scalar | T::Number),
        Ty::Boolean => matches!(param, T::Scalar | T::Boolean),
        Ty::Date => matches!(param, T::Scalar | T::Date),
        Ty::Datetime => matches!(param, T::Scalar | T::Datetime),
        Ty::File => param == T::File,
        Ty::List { of, .. } if param == T::Nested => is_a_list(of),
        Ty::Tuple { of, rest } if param == T::Nested => of.iter().flatten().all(is_a_list) && rest.as_ref().and_then(|rest| rest.of.as_deref()).is_none_or(is_a_list),
        // A list of numbers is a list here: its members are the member rule's
        // (families::calls `check_member_type`).
        Ty::List { .. } | Ty::Tuple { .. } => matches!(param, T::List | T::AnyList | T::Numbers | T::Dates | T::Datetimes | T::Texts),
        Ty::Dict { .. } => param == T::Dict,
        Ty::Json | Ty::Record(_) | Ty::HeldRecord(_) => false,
    }
}

/// Whether a member of a list handed where a list of lists or of pairs is
/// asked is one. A member that may be absent is taken, as `List.flat` skips one.
fn is_a_list(member: &Ty) -> bool {
    match member {
        Ty::List { .. } | Ty::Tuple { .. } | Ty::Absent | Ty::Never => true,
        Ty::MaybeAbsent(of) | Ty::Branded { of, .. } => is_a_list(of),
        Ty::Union(members) => members.iter().all(is_a_list),
        _ => false,
    }
}

/// `describeParamType`.
pub fn describe_param_type(param: ParamType) -> &'static str {
    match param {
        T::Scalar => "one plain value (text, a number, a boolean or a date)",
        T::Text => "text",
        T::Number => "a number",
        T::Boolean => "a boolean",
        T::Date => "a date",
        T::Datetime => "a date and time",
        T::File => "a file",
        T::List => "a list",
        T::AnyList => "a list",
        T::Nested => "a list of lists or of pairs",
        T::Numbers => "a list of numbers",
        T::Dates => "a list of dates",
        T::Datetimes => "a list of date and times",
        T::Texts => "a list of text",
        T::Any => "any value",
        T::Record => "a record or a dict",
        T::Dict => "a dict (what `List.groupBy` or `List.keyBy` answers, or a `{ … }` literal)",
        T::Options => "a map of settings",
        T::Function => "a function",
        T::Type => "a type",
        T::Shape => "a node declaration",
    }
}

/// Where a built-in answers nothing at run time though its declared type is
/// a value: the arguments whose absence it passes on, and the arguments it
/// reads a day out of, which answer nothing when they read as no date.
struct Absence {
    absent_in: &'static [usize],
    read_as_day: &'static [usize],
}

fn absence_of(name: &str) -> Option<Absence> {
    let (absent_in, read_as_day): (&'static [usize], &'static [usize]) = match name {
        "TRIM" | "LOWER" | "UPPER" | "TOSTRING" | "TEXT.SLUG" | "TEXT.PAIRS" => (&[0], &[]),
        // The text functions from Gleam's `string` that answer text.
        "TEXT.REPLACE_ALL" | "TEXT.TRIM_START" | "TEXT.TRIM_END" | "TEXT.REMOVE_PREFIX" | "TEXT.REMOVE_SUFFIX" | "TEXT.CROP" | "TEXT.REPEAT" | "TEXT.CAPITALISE" | "TEXT.FIRST" | "TEXT.LAST"
        | "TEXT.SLICE" | "TEXT.DROP_START" | "TEXT.DROP_END" | "TEXT.PAD_START" | "TEXT.PAD_END" | "TEXT.REVERSE" => (&[0], &[]),
        "NUMBER.TO_TEXT" | "BOOLEAN.TO_TEXT" | "DATETIME.TO_DATE" | "DATETIME.FORMAT" => (&[0], &[]),
        // The URL functions from Gleam's `uri` that read a text and answer text, a URL's parts or pairs.
        "URL.PARSE" | "URL.ORIGIN" | "URL.PARSE_QUERY" | "URL.PERCENT_ENCODE" | "URL.PERCENT_DECODE" => (&[0], &[]),
        "URL.MERGE" => (&[0, 1], &[]),
        // The retired readers of any plain value: text that reads as no date answers nothing.
        "DATE" | "DATETIME" => (&[0], &[0]),
        // A date or a date and time is always a day; text is read by `Date.parse` or `DateTime.parse` first.
        "DATE.FORMAT_ISO" | "DATE.ADD_DAYS" | "DATE.FORMAT" => (&[0], &[]),
        "DATE.DAYS_BETWEEN" => (&[0, 1], &[]),
        "DATETIME.AT" => (&[0, 1, 2], &[]),
        _ => return None,
    };
    Some(Absence { absent_in, read_as_day })
}

/// Whether `builtin` answers absent for an absent argument at `index`
/// rather than refusing it: `Number.toText(Number.smallest(xs)) ?? ""` is
/// typed `text | null`, where `Number.abs` of a number that may be absent
/// is refused.
pub fn passes_absence_on(builtin: &Builtin, index: usize) -> bool {
    absence_of(builtin.name).is_some_and(|rule| rule.absent_in.contains(&index))
}

/// Whether a call of `builtin` on arguments of these types may answer
/// nothing where its declared type is a value: `T | absent` exactly when
/// the run can answer null, as TypeScript types a function that can return
/// `undefined`. An argument of a kind the parameter refuses was reported
/// already, and adds nothing here.
pub fn answer_may_be_absent(builtin: &Builtin, args: &[Option<Ty>]) -> bool {
    fn absent(ty: &Ty) -> bool {
        matches!(ty, Ty::MaybeAbsent(_) | Ty::Absent)
    }
    fn always_a_day(ty: &Ty) -> bool {
        match ty {
            Ty::Date | Ty::Datetime | Ty::Never => true,
            Ty::Union(members) => members.iter().all(always_a_day),
            _ => false,
        }
    }
    let Some(rule) = absence_of(builtin.name) else { return false };
    let at = |index: usize| args.get(index).and_then(Option::as_ref);
    rule.absent_in.iter().filter_map(|&i| at(i)).any(absent)
        || rule.read_as_day.iter().any(|&i| {
            at(i).is_some_and(|ty| !always_a_day(ty) && builtin.param_at(i).is_some_and(|param| param_accepts(param.ty, ty)))
        })
}

/// `BARE_COERCER_RETURNS`: the bare coercers and the type they retype to.
pub fn bare_coercer_returns(function: &str) -> Option<Ty> {
    match function {
        "date" => Some(Ty::Date),
        "datetime" => Some(Ty::Datetime),
        "number" => Some(Ty::Number),
        _ => None,
    }
}

/// `movementMetaKeyType` (checker/meta.ts): what an `@key` read is.
pub fn movement_meta_key_type(key: &str) -> Option<Ty> {
    match key {
        "current_date" => Some(Ty::Date),
        "current_timestamp" => Some(Ty::Datetime),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use movement_parser::surface::table::TYPED_SORTS;

    /// The library's typed sorts are the parser's `TYPED_SORTS`, in its
    /// order: a plain row taking a list of the sort's members, and a keyed
    /// row by the tree's name.
    #[test]
    fn the_typed_sorts_are_the_tables() {
        let keyed: Vec<&str> = TYPED_SORTS_BY.iter().map(|b| b.name).collect();
        assert_eq!(keyed, TYPED_SORTS.iter().map(|s| s.keyed).collect::<Vec<_>>());
        for sort in TYPED_SORTS {
            let plain = lookup_builtin(sort.plain).unwrap_or_else(|| panic!("{} has a library row", sort.plain));
            assert_eq!(plain.params.first().and_then(|p| p.ty.members()), Some(sort.members), "{}", sort.plain);
            assert!(std::ptr::eq(builtin_under(sort.keyed).unwrap(), TYPED_SORTS_BY.iter().find(|b| b.name == sort.keyed).unwrap()));
        }
        let plain = STANDARD_LIBRARY.iter().filter(|b| movement_parser::surface::table::is_typed_sort(b.name)).count();
        assert_eq!(plain, TYPED_SORTS.len());
    }
}
